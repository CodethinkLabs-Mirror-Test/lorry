//!
//! Helper for toggling components of Lorry
//!

use axum::serve;
use config::Configuration;
use config::{Downstream as DownstreamConfig, DEFAULT_ALERT_THRESHOLD};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::config::{self, Smtp};
use crate::downstream::git_lab::GitLabDownstream;
use crate::downstream::local::LocalDownstream;
use crate::downstream::Downstream;
use crate::executor::DefaultExecutor;
use crate::give_job::{DBJobAllocator, DBRecorder};
use crate::notify::{DbNotifier, Notifier};
use crate::read_config::{ConfigSource, DBConfigReader};
use crate::scheduler::{self, component, IntervalConfigReader, SchedulerBuilder, Tracker};
use crate::shutdown::{graceful_shutdown, ShutdownHandle};
use crate::state_db::{self, StateDatabase};
use crate::url_builder::UrlBuilder;
use crate::web::ControllerSettings;
use crate::{init_config, parse_hostname, web};
use tokio::sync::watch::{channel as watch, Sender as WatchSender};

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Error occured while initializing database: {0}")]
    Db(#[from] sqlx::Error),

    #[error("Config reader startup error: {0}")]
    ConfigReader(String),

    #[error("Scheduler startup error: {0}")]
    Scheduler(String),

    #[error("Notifier startup error: {0}")]
    Notifier(String),

    #[error("Web UI startup error for {addr} : {msg}")]
    Http { msg: String, addr: SocketAddr },
}

/// Config poller state
#[derive(Debug)]
pub enum ConfigPoller {
    Standalone,
    Worker,
    Disabled,
}

impl From<&Harness<'_>> for ConfigPoller {
    fn from(h: &Harness) -> Self {
        match (h.enable_config_poller, h.enable_scheduler) {
            (true, true) => ConfigPoller::Worker,
            (true, false) => ConfigPoller::Standalone,
            (false, true) => ConfigPoller::Disabled,
            (false, false) => ConfigPoller::Disabled,
        }
    }
}

/// Toggle components of Lorry
pub struct Harness<'a> {
    pub enable_http: bool,
    pub enable_scheduler: bool,
    pub enable_config_poller: bool,
    pub enable_notifier: bool,
    pub config: &'a Configuration,
    pub config_src: &'a Vec<ConfigSource>,
}

impl<'a> Harness<'a> {
    /// Setup the DB and run any migrations.
    async fn init_db(&self) -> Result<StateDatabase, Error> {
        state_db::init_and_migrate(&self.config.state_db).await?;
        let db = StateDatabase::connect(&self.config.state_db, false).await?;
        tracing::info!("Database initialized");
        Ok(db)
    }

    /// Run the config reader as a standalone component or managed by the
    /// scheduler dependent on CLI flags -
    ///
    /// - `process-jobs`
    /// - `poll-config`
    ///
    /// Config reader waits for new configuration changes and populates
    /// db accordingly.
    async fn run_config_reader(&self, db: &StateDatabase) -> Result<Option<DBConfigReader>, Error> {
        // Initialize config reader
        let config_reader = match ConfigPoller::from(self) {
            ConfigPoller::Standalone => {
                tracing::info!("Running standalone config poller");
                init_config(self.config_src, db)
                    .await
                    .map_err(|e| Error::ConfigReader(e.to_string()))?;
                let db = db.clone();
                let interval = self.config.configuration_update_period;
                let cfg_src_thread = self.config_src.clone();
                tokio::task::spawn(async move {
                    let reader = IntervalConfigReader {
                        config_reader: component(DBConfigReader {
                            db,
                            config: cfg_src_thread,
                        }),
                        interval: interval.into(),
                        db_lock: Arc::new(Mutex::new(())),
                    };
                    reader.read().await.expect("Error refreshing configuration");
                });
                None
            }
            ConfigPoller::Worker => {
                tracing::info!("Launching config poller with multi-threaded worker");
                init_config(self.config_src, db)
                    .await
                    .map_err(|e| Error::ConfigReader(e.to_string()))?;
                Some(DBConfigReader {
                    db: db.clone(),
                    config: self.config_src.clone(),
                })
            }
            ConfigPoller::Disabled => None,
        };
        Ok(config_reader)
    }

    /// Run the scheduler dependent on the cli flag `process-jobs`
    ///
    /// Scheduler is responsible for handling workers and components, allocating
    /// jobs, executing jobs and recording results.
    async fn run_scheduler(
        &self,
        db: &StateDatabase,
        config_reader: Option<DBConfigReader>,
        settings: &ControllerSettings,
    ) -> Result<(Option<ShutdownHandle>, Option<Tracker>), Error> {
        tracing::info!("Running scheduler");
        // Setup the workerlib
        let mut workerlib_args = workerlib::Arguments {
            pack_threads: Some(self.config.clone.n_threads),
            use_git_binary: matches!(self.config.clone.engine, config::CloneEngine::GitBinary)
                .into(),
            git_config_path: self.config.git_config.path.clone(),
            sha256sum_required: self
                .config
                .sha256sums_required
                .is_some_and(|required| required),
            check_ssl_certificates: true,
            ..Default::default()
        };
        workerlib_args
            .working_area
            .clone_from(&self.config.working_area);
        if let Some(maximum_redirects) = self.config.maximum_redirects {
            workerlib_args.maximum_redirects = maximum_redirects
        };

        // Build url_builder
        let url_builder = match self.config.downstream.clone() {
            DownstreamConfig::Gitlab {
                hostname,
                username,
                insecure,
                gitlab_private_token,
                gitlab_private_token_file,
            } => UrlBuilder::default()
                .hostname(&hostname)
                .username(username)
                .insecure(insecure)
                .private_token(gitlab_private_token)
                .token_file(gitlab_private_token_file),
            DownstreamConfig::Local { base_dir } => {
                UrlBuilder::default().base_dir(base_dir.to_str().unwrap())
            }
        };

        // Build the scheduler
        let scheduler = SchedulerBuilder::default()
            .url_builder(url_builder)
            .threads(self.config.n_threads)
            .config_reader_interval(self.config.configuration_update_period.into())
            .build(
                &workerlib_args,
                DBJobAllocator(db.clone(), settings.clone()),
                DBRecorder(db.clone()),
                config_reader,
                DefaultExecutor {},
            );

        // Run the scheduler
        let (_shutdown, _tracker) = scheduler
            .schedule_all()
            .await
            .map_err(|e| Error::Scheduler(e.to_string()))?;
        let shutdown = Some(_shutdown);
        let tracker = Some(_tracker);
        Ok((shutdown, tracker))
    }

    /// Run the notifier dependent on Lorry configuration. Sends email alerts to
    /// participants after a specified failure threshold is reached.
    async fn run_notifier(&self, db: &StateDatabase, smtp_config: &Smtp) -> Result<(), Error> {
        db.write_notification_threshold(
            smtp_config
                .alert_threshold
                .unwrap_or(DEFAULT_ALERT_THRESHOLD)
                .into(),
        )
        .await
        .expect("Unable to write notification threshold");

        let mut notifier =
            Notifier::builder()
                .endpoint(&smtp_config.endpoint)
                .tls(smtp_config.tls_config())
                .from_address(&smtp_config.from_address)
                .alert_groups(&self.config.alert_groups.clone().map_or(
                    Vec::new(),
                    |alert_config| {
                        alert_config
                            .iter()
                            .map(|group| (group.recipient.to_string(), group.pattern.to_string()))
                            .collect()
                    },
                ))
                .lorry_url_base(&smtp_config.base_url.clone().unwrap()); // set in config.rs
        if let Some(port) = smtp_config.port {
            notifier = notifier.port(port);
        }
        if let Some(username) = &smtp_config.username {
            notifier = notifier.credentials(username, &smtp_config.password.clone().unwrap());
        }
        let notifier = notifier
            .build()
            .map_err(|e| Error::Notifier(e.to_string()))?;
        let notifier = DbNotifier(db.clone(), notifier);
        // FIXME: Wire in shutdown
        tokio::spawn(async move {
            tracing::info!("Launching SMTP Notifier");
            notifier.poll().await
        });
        Ok(())
    }

    /// Run the Lorry Web UI dependent on the cli flag - `enable-http` and
    /// consume database
    async fn run_http(
        &self,
        db: StateDatabase,
        settings: &ControllerSettings,
        tracker: Option<Tracker>,
    ) -> Result<WatchSender<i32>, Error> {
        // Run/serve the web UI
        tracing::info!(
            "Launching http server listening on port {}",
            self.config.port
        );
        let app = web::app(
            db.into(),
            settings.clone(),
            tracker.unwrap_or(scheduler::tracker()),
        )
        .await;
        let addr = SocketAddr::from(([0, 0, 0, 0], self.config.port));
        let listener = TcpListener::bind(addr).await.map_err(|e| Error::Http {
            msg: e.to_string(),
            addr,
        })?;
        let (tx, mut web_rx) = watch(1);
        tokio::task::spawn(async move {
            serve(listener, app.router)
                .with_graceful_shutdown(async move { web_rx.changed().await.unwrap() })
                .await
                .expect("Failed to run server..");
        });
        Ok(tx)
    }

    /// Run Lorry components configurable via cli flags. Return shutdown handle
    /// for components requiring graceful shutdown.
    pub async fn run(self) -> Result<(), Error> {
        // Lookup the hostname of this system
        let resolved_hostname = hostname::get()
            .expect("Failed to resolve hostname")
            .into_string()
            .unwrap();
        tracing::info!("Initializing Lorry controller {}", resolved_hostname);

        let db = self.init_db().await?;

        // Initialize downstream
        let downstream = match &self.config.downstream {
            DownstreamConfig::Gitlab {
                hostname,
                insecure,
                gitlab_private_token,
                gitlab_private_token_file,
                ..
            } => {
                // Get the hostname (and optional port) of the downstream mirror host
                let hostname = match parse_hostname(hostname, *insecure) {
                    Ok(hostname) => hostname,
                    Err(err) => panic!("failed to load controller config:\n{err}"),
                };
                Downstream::GitLab(GitLabDownstream::new(
                    hostname,
                    self.config.visibility,
                    gitlab_private_token.clone(),
                    gitlab_private_token_file.clone(),
                    *insecure,
                ))
            }
            DownstreamConfig::Local { base_dir } => Downstream::Local(LocalDownstream {
                base_dir: base_dir.into(),
            }),
        };

        // Set the web UI settings
        let settings = web::ControllerSettings {
            downstream,
            configuration_directory: self.config_src.iter().map(|source| source.path()).collect(),
            hostname: resolved_hostname,
            current_pid: std::process::id(),
            namespace_depth: self.config.namespace_depth,
        };

        let mut shutdown: Option<ShutdownHandle> = None;
        let mut tracker: Option<Tracker> = None;
        let mut web_tx: Option<WatchSender<i32>> = None;

        // Initialize config reader
        let config_reader = self.run_config_reader(&db).await?;

        // Initialize scheduler
        if self.enable_scheduler {
            (shutdown, tracker) = self.run_scheduler(&db, config_reader, &settings).await?;
        }

        // Initialize notifier
        if self.enable_notifier {
            if let Some(smtp_config) = &self.config.smtp {
                self.run_notifier(&db, smtp_config).await?;
            } else {
                tracing::warn!("No smtp configuration found, exiting notifier.");
            }
        };

        if self.enable_http {
            let tx = self.run_http(db, &settings, tracker).await?;
            web_tx = Some(tx);
        }

        // Sleep forever and attempt to shutdown gracefully
        graceful_shutdown(shutdown).await;
        if let Some(web_tx) = web_tx {
            web_tx.send(1).unwrap();
        }
        Ok(())
    }
}
