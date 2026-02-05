//!
//! Lorry2 mirrors upstream Git repos and raw files into a downstream store.
//!
//! Before anything is run, the Lorry programme needs to be configured
//! (`workerlib::Config`), and what is to be mirrored needs to be specified
//! (`workerlib::ReadConfig`).  A "lorry" outlines how something (e.g. a Git repo) is to
//! be mirrored.  It is specified across a `.yaml` and a `.conf` file:
//!
//! * The `.conf` file specifies: how often it is to be mirrored; the mirror
//!   timeout; the group the downstream repo will be part of; the `.yaml`
//!   files that hold the rest of the information.
//! * The `.yaml` specifies: whether this Lorry is mirroring a raw file, or a
//!   Git repo; the URL of the target; the ref patterns to fetch/ignore (if the
//!   Lorry is for a Git repo).
//!
//! Lorries and jobs are related but conceptually different; a lorry is a
//! record/description of what is to be mirrored.  A job is that mirroring
//! operation actually being run.
//!
//! Lorry can now be run: config is loaded & validated/filtered; the
//! downstream GitLab PAT token is loaded; the [state_db] is setup (migrations run);
//! the web UI is configured & launched; the [workerlib] is configured; the
//! Lorries are loaded from config files into the [state_db]; the
//! [scheduler] configured & run.
//!
//! The [scheduler] is the engine - it uses its poller to poll the [state_db] for the
//! next Lorry that's to be run, and pushes it onto the queue. The scheduler
//! also has workers.  When a worker is ready to do some work, it pops the next
//! Lorry off this shared queue, and lets the poller know it has accepted that
//! Lorry.  The poller uses the [state_db] to issue a job for the Lorry in question and
//! gives this job to the worker.  The worker has a single runner, which
//! implements the `Executor` trait and can thus actaully run the job. This
//! runner makes use of the `workerlib` to actually run the job (i.e. do the
//! mirroring).
//!
//! Jobs carry out the mirroring specified by a Lorry.  This means they fetch a
//! remote Git repo or raw file, and then push this into a [downstream] store.
//! For now this means pushing into a local GitLab server.
//!
//! The [state_db] has been mentioned a few times already.  It stores: lorries;
//! info about the jobs assocated with each lorry; info about refs mirrored by
//! a job; warnings and errors assocated with with each job and its refs.  It's
//! used by the scheduler, as mentioned above, as well as the web UI.
//!
//! The [web] UI displays info about: the Lorry programme; the lorries it's
//! managing; the jobs for each lorry, and associated warnings & errors.  It
//! also allows admins to reschedule & cancel jobs.
//!

#![deny(missing_docs)]

use ansi_term::Colour::{Green, Red, Yellow};
use axum::serve;
use backoff::ExponentialBackoff;
use clap::{arg, Parser};
use config::{
    load_raw, Downstream as DownstreamConfig, DEFAULT_ALERT_THRESHOLD, DEFAULT_INSECURE_HTTP,
};
use config::{verify_cfg, Configuration};
use downstream::gitlab::GitLabDownstream;
use downstream::local::LocalDownstream;
use downstream::Downstream;
use notify::{DbNotifier, Notifier};
use read_config::ConfigSource;
use scheduler::ShutdownHandle;
use std::error::Error;
use std::panic::set_hook;
use std::sync::Arc;
use std::{net::SocketAddr, path::PathBuf};
use tokio::net::TcpListener;
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::Mutex;
use tracing::Level;
use url::Url;
use url_builder::UrlBuilder;
use workerlib::workspace::Workspace;

mod comms;
mod config;
mod downstream;
mod executor;
mod give_job;
mod linter;
mod logging;
mod notify;
mod read_config;
mod scheduler;
mod state_db;
mod url_builder;
mod validator;
mod web;
mod worker;

use crate::config::{make_workspace_name, ConfgitTokenSource, Prefer, TokenSource};
use crate::executor::DefaultExecutor;
use crate::give_job::{DBJobAllocator, DBRecorder};
use crate::read_config::DBConfigReader;
use crate::state_db::StateDatabase;

/// The default behavior of Lorry is to immediately shutdown anytime a thread
/// panics for any reason.
const FAIL_FAST: bool = true;

/// Lorry Controller
#[derive(Parser)]
struct ControllerCommandLineArguments {
    /// Path to your configuration file
    #[arg(long = "config")]
    config_file: Option<PathBuf>,

    /// Logging level
    #[arg(long = "level")]
    pub log_level: Option<Level>,

    /// Poll the configuration and update the database for scheduling
    #[arg(long = "poll-config", default_value = "true")]
    pub poll_config: Option<bool>,

    /// Process jobs from the database
    #[arg(long = "process-jobs", default_value = "true")]
    pub process_jobs: Option<bool>,

    /// Enable the http interface
    #[arg(long = "enable-http", default_value = "true")]
    pub enable_http: Option<bool>,

    /// Validate a Lorry configuration file
    #[arg(long = "validate")]
    validate: Option<PathBuf>,

    /// Allow duplicate mirrors and raw files in config validation
    #[arg(long = "allow-duplicates", default_value = "false")]
    validate_allow_duplicates: bool,

    /// Print version and compilation information and exit
    #[arg(long = "version", default_value = "false")]
    version: bool,
}

/// The `hostname` parameter in the config can contain only a name and a port
/// number. This checks to make sure no scheme was specified and then converts
/// it to a Url object with `https` as the default scheme.
// It would be nice in the future to check no credentials or path was provided
// either.
fn parse_hostname(hostname: &str, insecure: bool) -> Result<Url, String> {
    // Confirm that no scheme has been specified in hostname
    if let Ok(tmp_url) = Url::parse(hostname) {
        if tmp_url.host().is_some() {
            return Err(format!("It looks like you've specified a scheme in `hostname` in the controller config - please do not!: {hostname}"));
        }
    }

    // Use https as default here. Swapping out for http or ssh is handled in
    // `distributed::minion::run_job` (at time of writing)
    if insecure {
        eprintln!("WARNING: communicating over plain text, do not use this in production");
        Url::parse(&format!("http:{hostname}"))
            .map_err(|e| format!("failed to parse hostname {hostname}: {e}"))
    } else {
        Url::parse(&format!("https:{hostname}"))
            .map_err(|e| format!("failed to parse hostname {hostname}: {e}"))
    }
}

/// Initialize the configuration at start, if the configuration is not
/// available it will crash the server immediately. Subsequent updates are
/// handled by the ConfigPoller.
#[tracing::instrument(name = "init_config", skip_all)]
async fn init_config(sources: &[ConfigSource], db: &StateDatabase) -> Result<(), Box<dyn Error>> {
    let config_reader = DBConfigReader {
        db: db.clone(),
        config: sources.to_vec(),
    };
    for config_src in sources.iter() {
        match config_src {
            ConfigSource::Local(_) => config_reader.read_config().await?,
            ConfigSource::Remote {
                connection_timeout, ..
            } => {
                let backoff = ExponentialBackoff {
                    max_elapsed_time: Some(*connection_timeout),
                    ..Default::default()
                };
                backoff::future::retry(backoff.clone(), || async {
                    tracing::info!(
                        "Initializing configuration for {:?} seconds",
                        backoff.get_elapsed_time()
                    );
                    config_reader
                        .read_config()
                        .await
                        .map_err(|e| format!("Timeout Error: {e}"))?;
                    Ok(())
                })
                .await?
            }
        }
        // Purge all jobs recorded as running since the scheduler is only now
        // initializing and no jobs can be running.
        let n_rows = db.reset().await?;
        if n_rows > 0 {
            tracing::info!("Reset {} lorries", n_rows);
        }
        // FIXME merge here
    }

    Ok(())
}

/// Gracefully shutdown the axum server when a signal is received
async fn graceful_shutdown(shutdown_func: ShutdownHandle) {
    let mut interrupt_future =
        signal(SignalKind::interrupt()).expect("Failed to setup interrupt signal");
    let mut terminate_future =
        signal(SignalKind::terminate()).expect("Failed to setup terminate signal");

    tokio::select! {
        _ = interrupt_future.recv() => {},
        _ = terminate_future.recv() => {},
    }

    tracing::info!("caught interrupt, shutting down lorry, peacefully.");
    shutdown_func.shutdown().await;
    // Tracing guard dropped and flushed
}

/// Load Lorry's configuration either from a remote or local source
fn load_confgit_source(config: &Configuration) -> Result<Vec<ConfigSource>, Box<dyn Error>> {
    let mut sources: Vec<ConfigSource> = Vec::new();
    for source in config.config_source.iter() {
        let source = match source {
            config::ConfigSource::Local { path } => ConfigSource::Local(path.to_path_buf()),
            config::ConfigSource::Repository {
                url,
                branch,
                connection_timeout,
                confgit_token,
            } => {
                let hostname = url.host_str().unwrap();
                let mut confgit_username = None;
                let mut confgit_insecure = DEFAULT_INSECURE_HTTP;
                let workspace =
                    Workspace::new(config.working_area.as_path(), &make_workspace_name(url));
                workspace.init_if_missing(false, false)?;
                let mut confgit_token = confgit_token.to_owned();

                match &config.downstream {
                    DownstreamConfig::Gitlab {
                        private_token: gitlab_private_token,
                        insecure,
                        username,
                        ..
                    } => {
                        // Look for confgit specific token then fall back to
                        // general private token if unspecified
                        if confgit_token.is_none() {
                            confgit_token =
                                gitlab_private_token.as_ref().map(|t| t.to_owned().into());
                        }
                        confgit_username = username.clone();
                        confgit_insecure = *insecure;
                    }
                    #[cfg(feature = "github")]
                    DownstreamConfig::GitHub { auth_method, .. } => {
                        // Look for confgit specific token then fall back to
                        // general private token if unspecified
                        if confgit_token.is_none() {
                            confgit_token = auth_method.to_owned().into()
                        }
                        confgit_insecure = DEFAULT_INSECURE_HTTP;
                    }

                    DownstreamConfig::Local { base_dir: _ } => {}
                }

                let pull_url = UrlBuilder::default()
                    .hostname(hostname)
                    .username(confgit_username)
                    .port(url.port())
                    .insecure(confgit_insecure);
                let pull_url = match (confgit_token) {
                    Some(ConfgitTokenSource::Token(t)) => {
                        pull_url.private_token(Some(TokenSource::Token(t.clone())))
                    }
                    Some(ConfgitTokenSource::File(f)) => {
                        pull_url.private_token(Some(TokenSource::File(f.clone())))
                    }
                    #[cfg(feature = "github")]
                    Some(ConfgitTokenSource::GitHubAppAuth(app)) => {
                        pull_url.github_app_token(app.to_owned())
                    }
                    None => pull_url,
                };
                ConfigSource::Remote {
                    repository_path: url.path().to_string(),
                    workspace,
                    builder: pull_url,
                    global_git_config: config.git_config.path.clone(),
                    branch_name: branch.to_string(),
                    connection_timeout: (*connection_timeout).into(),
                }
            }
        };
        sources.push(source);
    }
    Ok(sources)
}

/// Lorry entry point
#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // Get command line args
    let args = ControllerCommandLineArguments::parse();

    // Set a panic hook/handler
    std::panic::set_hook(Box::new(|info| {
        eprintln!("=====💣=¡Don't panic, Lorry has panicked!=💣=====");
        eprintln!("{}", workerlib::redact::redact(info));
        eprintln!("=================================================");
    }));

    if FAIL_FAST {
        let default_handler = std::panic::take_hook();
        set_hook(Box::new(move |info| {
            default_handler(info);
            std::process::exit(1);
        }));
    }

    if args.version {
        let pkg_version = env!("CARGO_PKG_VERSION");
        let commit = option_env!("LORRY_COMMIT")
            .map(|s| &s[0..7])
            .unwrap_or_default();
        let toolchain_version = env!("LORRY_TOOLCHAIN_VERSION");
        println!("lorry {pkg_version} {commit} (built with rust {toolchain_version})");
        return Ok(());
    }

    // Validate a lorry confgit file and record stats
    // If Lorry is run to validate, exit the process after validation
    if let Some(validate_test_dir) = args.validate {
        let linter = crate::linter::Linter::new(&validate_test_dir);
        match linter.lint() {
            Ok(_) => {
                let _ = linter.stats().map(|stats| println!("{stats}"));
            }
            Err(errors) => {
                if errors.iter().any(|e| match e {
                    linter::LinterError::Config(_) => {
                        eprintln!("{0}:\n{1}", Red.paint("[ERROR]"), e);
                        true
                    }
                    linter::LinterError::DuplicateRawFiles(url, _) => {
                        if args.validate_allow_duplicates {
                            eprintln!("{0}: Duplicate Raw File: {1}", Yellow.paint("[WARN]"), url);
                            false
                        } else {
                            eprintln!("{0}: Duplicate Raw File: {1}", Red.paint("[ERROR]"), url);
                            true
                        }
                    }
                    linter::LinterError::DuplicateGitMirrors(url, _) => {
                        if args.validate_allow_duplicates {
                            eprintln!(
                                "{0}: Duplicate Git Mirror: {1}",
                                Yellow.paint("[WARN]"),
                                url
                            );
                            false
                        } else {
                            eprintln!("{0}: Duplicate Git Mirror: {1}", Red.paint("[ERROR]"), url);
                            true
                        }
                    }
                    // Exit if there's a GitLab name error
                    linter::LinterError::GitLabName(gitlab_error) => {
                        match gitlab_error {
                            validator::GitLabNameError::Group(error_msg)
                            | validator::GitLabNameError::SubGroup(error_msg)
                            | validator::GitLabNameError::Project(error_msg)
                            | validator::GitLabNameError::Path(error_msg) => {
                                eprintln!("{0}: {1}", Red.paint("[ERROR]"), error_msg);
                            }
                        }
                        true
                    }
                    linter::LinterError::RefPattern(url, _) => {
                        eprintln!(
                            "{0}: No ref-patterns specified: {1}",
                            Yellow.paint("[WARN]"),
                            url
                        );
                        false
                    }
                }) {
                    std::process::exit(1)
                } else {
                    let _ = linter.stats().map(|stats| println!("{stats}"));
                }
            }
        };
        eprintln!("{0}", Green.paint("[OK]"));
        std::process::exit(0)
    }

    let config_path = args.config_file.unwrap_or("controller.conf".into());

    // Load up the TOML config
    let raw_config = match load_raw(config_path.as_path()) {
        Ok(raw_config) => raw_config,
        Err(err) => {
            panic!("Failed to deserialize config:\n{err}");
        }
    };

    logging::init_logger(args.log_level.unwrap_or(raw_config.logging.level))?;

    // Parse and verify the configuration is valid
    //
    // Also loads the GitHub/Lab PAT
    let config = match verify_cfg(raw_config) {
        Ok(config) => config,
        Err(err) => {
            panic!("failed to load controller config:\n{err}");
        }
    };

    let config_src = load_confgit_source(&config)?;

    // Gitlab insecure is defaulted to false to be safe despite no calls being
    // made to gitlab for a local downstream
    let insecure = if let DownstreamConfig::Gitlab { insecure, .. } = config.downstream {
        insecure
    } else {
        DEFAULT_INSECURE_HTTP
    };
    // Initialize the global git config
    workerlib::git_config::Config(config.git_config.path.clone()).setup(
        (&config.git_config.username, &config.git_config.email),
        config.n_threads as i64,
        insecure,
        Some(&config.http_version.to_string()),
        &config.git_config.askpass_program,
        config.git_config.credentials_file.as_deref(),
    )?;

    // Setup the DB and run any migrations
    state_db::init_and_migrate(&config.state_db).await?;
    let db = StateDatabase::connect(&config.state_db, false).await?;
    tracing::info!("Database initialized");

    // Initialize downstream
    let (downstream, url_builder) = match config.downstream {
        DownstreamConfig::Gitlab {
            hostname,
            insecure,
            private_token,
            username,
        } => {
            // Get the hostname (and optional port) of the downstream mirror host
            let host_url = match parse_hostname(&hostname, insecure) {
                Ok(hostname) => hostname,
                Err(err) => panic!("failed to load controller config:\n{err}"),
            };

            let private_token = private_token
                .prefer("LORRY_GITLAB_PRIVATE_TOKEN")
                .expect("No gitlab private token supplied though env or config");

            let downstream =
                GitLabDownstream::new(host_url, config.visibility, private_token.clone(), insecure);

            let url = UrlBuilder::default()
                .hostname(&hostname)
                .username(username)
                .insecure(insecure)
                .private_token(Some(private_token));

            (Downstream::GitLab(downstream), url)
        }
        DownstreamConfig::Local { base_dir } => {
            let d = Downstream::Local(LocalDownstream {
                base_dir: base_dir.clone(),
            });

            let u = UrlBuilder::default().base_dir(base_dir.to_str().unwrap());

            (d, u)
        }
        #[cfg(feature = "github")]
        DownstreamConfig::GitHub {
            private_repo,
            auth_method,
        } => {
            use downstream::github;

            let mut url_builder: UrlBuilder = UrlBuilder::default()
                .hostname(downstream::github::BASE_URL)
                .insecure(insecure);
            let auth = match auth_method {
                config::GitHubTokenSource::GitHubAppAuth { inner: app_auth } => {
                    let r = github::GitHubAuthSource::App {
                        app_id: app_auth.app_id,
                        private_key: jsonwebtoken::EncodingKey::from_rsa_pem(
                            &tokio::fs::read(&app_auth.private_key_file).await?,
                        )?,
                    };
                    url_builder = url_builder.github_app_token(app_auth);
                    r
                }
                config::GitHubTokenSource::TokenSource { username, token } => {
                    url_builder = url_builder.username(Some(username)).private_token(token.clone());
                    github::GitHubAuthSource::Token(
                        token
                            .prefer("LORRY_GITHUB_PRIVATE_TOKEN")
                            .expect("No github private token supplied though env or config"),
                    )
                }
            };

            let downstream = github::GitHubDownstream {
                private_downstream: private_repo,
                auth,
            };

            (Downstream::GitHub(downstream), url_builder)
        }
    };

    // Lookup the hostname of this system
    let resolved_hostname = hostname::get()?.into_string().unwrap();
    tracing::info!("Initializing Lorry controller {}", resolved_hostname);

    // Set the web UI settings
    let settings = web::ControllerSettings {
        downstream,
        configuration_directory: config_src.iter().map(|source| source.path()).collect(),
        hostname: resolved_hostname,
        current_pid: std::process::id(),
        namespace_depth: config.namespace_depth,
    };
    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));

    // Setup the workerlib
    let mut workerlib_args = workerlib::Arguments {
        pack_threads: Some(config.clone.n_threads),
        use_git_binary: matches!(config.clone.engine, config::CloneEngine::GitBinary).into(),
        git_config_path: config.git_config.path,
        sha256sum_required: config.sha256sums_required.is_some_and(|required| required),
        ..Default::default()
    };
    workerlib_args.working_area.clone_from(&config.working_area);
    if let Some(maximum_redirects) = config.maximum_redirects {
        workerlib_args.maximum_redirects = maximum_redirects
    };

    workerlib_args.check_ssl_certificates = !insecure;

    let mut tracker: Option<scheduler::Tracker> = None;
    let mut shutdown: Option<ShutdownHandle> = None;

    if args.poll_config.is_some_and(|poll| poll)
        && (args.process_jobs.is_none() || args.process_jobs.is_some_and(|process| !process))
    {
        tracing::info!("Running standalone config poller");
        init_config(&config_src, &db).await?;
        let db = db.clone();
        tokio::task::spawn(async move {
            let reader = scheduler::IntervalConfigReader {
                config_reader: scheduler::component(DBConfigReader {
                    db,
                    config: config_src.clone(),
                }),
                interval: std::time::Duration::from_secs(60), // FIXME
                db_lock: Arc::new(Mutex::new(())),
            };
            reader.read().await.expect("Error refreshing configuration");
        });
    } else if args.process_jobs.is_some_and(|process| process) {
        let mut config_reader: Option<DBConfigReader> = None;
        if args.poll_config.is_some_and(|poll| poll) {
            tracing::info!("Launching config poller with multi-threaded worker");
            init_config(&config_src, &db).await?;
            config_reader = Some(DBConfigReader {
                db: db.clone(),
                config: config_src.clone(),
            });
        } else {
            tracing::info!("Launching standalone multi-threaded worker");
        };

        // Build the scheduler
        let scheduler = scheduler::SchedulerBuilder::default()
            .url_builder(url_builder)
            .threads(config.n_threads)
            .config_reader_interval(config.configuration_update_period.into())
            .build(
                &workerlib_args,
                DBJobAllocator(db.clone(), settings.clone()),
                DBRecorder(db.clone()),
                config_reader,
                DefaultExecutor {},
            );

        // Run the scheduler
        let (_shutdown, _tracker) = scheduler.schedule_all().await?;
        shutdown = Some(_shutdown);
        tracker = Some(_tracker);
    };

    if let Some(smtp_config) = config.smtp {
        db.write_notification_threshold(
            smtp_config
                .alert_threshold
                .unwrap_or(DEFAULT_ALERT_THRESHOLD)
                .into(),
        )
        .await
        .expect("Unable to write notification threshold");

        let mut notifier = Notifier::builder()
            .endpoint(&smtp_config.endpoint)
            .tls(smtp_config.tls_config())
            .from_address(&smtp_config.from_address)
            .alert_groups(&config.alert_groups.map_or(Vec::new(), |alert_config| {
                alert_config
                    .iter()
                    .map(|group| (group.recipient.to_string(), group.pattern.to_string()))
                    .collect()
            }))
            .lorry_url_base(&smtp_config.base_url.unwrap()); // set in config.rs
        if let Some(port) = smtp_config.port {
            notifier = notifier.port(port);
        }
        if let Some(username) = smtp_config.username {
            notifier = notifier.credentials(&username, &smtp_config.password.unwrap());
        }
        notifier = notifier.batching_mode(smtp_config.batching);
        let notifier = notifier.build()?;
        let notifier = DbNotifier(db.clone(), notifier);
        // FIXME: Wire in shutdown
        tokio::spawn(async move {
            tracing::info!("Launching SMTP Notifier");
            notifier.poll().await
        });
    }

    // Run/serve the web UI
    if args.enable_http.is_some_and(|http| http) {
        tracing::info!("Launching http server listening on port {}", config.port);
        let app = web::app(
            db.into(),
            settings.clone(),
            tracker.unwrap_or(scheduler::tracker()),
        )
        .await;

        let listener = TcpListener::bind(addr).await?;

        serve(listener, app.router)
            .with_graceful_shutdown(graceful_shutdown(shutdown.unwrap()))
            .await
            .expect("Failed to run server..");

        Ok(())
    } else {
        loop {
            // FIXME FIXME FIXME
            tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn test_parse_hostname() {
        assert!(super::parse_hostname("https://archlinux.org/", false).is_err());
        assert!(super::parse_hostname("archlinux.org/", false).is_ok());
        assert!(super::parse_hostname("archlinux.org:909", false).is_ok());
        assert!(super::parse_hostname("name:secret@archlinux.org:909", false,).is_ok());
        assert!(super::parse_hostname("somehostname.org:909/hello", false,).is_ok());
        assert!(super::parse_hostname("mirrors/foo", false).is_ok())
    }
}
