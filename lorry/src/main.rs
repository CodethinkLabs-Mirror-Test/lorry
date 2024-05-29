use std::panic::{set_hook, take_hook};
use std::sync::Arc;
use std::{net::SocketAddr, path::PathBuf};

use axum::serve;
use clap::{arg, Parser};
use tokio::net::TcpListener;
use tracing::Level;
use url::Url;

mod comms;
mod config;
mod downstream;
mod give_job;
mod hosts;
mod read_config;
mod runner;
mod scheduler;
mod state_db;
mod url_builder;
mod web;
mod worker;

use crate::config::load;
use crate::downstream::DownstreamSetup;
use crate::state_db::StateDatabase;

/// The default behavior of Lorry is to immediately shutdown anytime a thread
/// panics for any reason.
const FAIL_FAST: bool = true;

#[derive(Parser)]
/// Lorry Controller
struct ControllerCommandLineArguments {
    #[arg(long = "config")]
    /// path to your configuration file
    config_file: Option<PathBuf>,
    #[arg(long = "level")]
    /// logging level
    pub log_level: Option<Level>,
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
        Url::parse(&format!("http:{}", hostname))
            .map_err(|e| format!("failed to parse hostname {hostname}: {e}"))
    } else {
        Url::parse(&format!("https:{}", hostname))
            .map_err(|e| format!("failed to parse hostname {hostname}: {e}"))
    }
}

#[tokio::main]
async fn main() {
    let args = ControllerCommandLineArguments::parse();

    if FAIL_FAST {
        let default_handler = std::panic::take_hook();
        set_hook(Box::new(move |info| {
            default_handler(info);
            std::process::exit(1);
        }));
    }

    let config_path = args.config_file.unwrap_or("controller.conf".into());
    let config = match load(config_path.as_path()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("failed to load controller config:\n{err}");
            return;
        }
    };

    tracing_subscriber::fmt()
        .compact()
        .with_line_number(true)
        .with_level(true)
        .with_max_level(args.log_level.unwrap_or(config.log_level))
        .init();

    tracing::info!("logger initialized");

    state_db::init_and_migrate(&config.state_db).await.unwrap();

    let db = StateDatabase::connect(&config.state_db, false)
        .await
        .unwrap();

    let db = Arc::new(db);

    tracing::info!("database initialized");

    let hostname = match parse_hostname(&config.hostname, config.insecure) {
        Ok(hostname) => hostname,
        Err(err) => panic!("failed to load controller config:\n{err}",),
    };

    let private_token = config
        .gitlab_private_token
        .clone()
        .expect("gitlab private token not set");

    // only gitlab is currently supported
    let downstream =
        async_convert::TryInto::<downstream::Downstream>::try_into(DownstreamSetup::Gitlab {
            hostname,
            downstream_visibility: config.visibility,
            private_token: private_token.clone(),
            insecure: config.insecure,
        })
        .await
        .expect("could not connect to downstream");

    let settings = web::ControllerSettings {
        downstream,
        configuration_directory: config.configuration_directory,
        confgit_url: config.confgit_url,
        confgit_branch: config.confgit_branch,
        confgit_update_period: config.confgit_update_period.into(),
        log_level: Some(config.log_level),
        n_threads: config.n_threads,
    };
    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let db_thread_1 = db.clone();
    let settings_thread_1 = settings.clone();
    let mut url_builder = url_builder::UrlBuilder::default();
    url_builder.username.clone_from(&config.username);
    url_builder.hostname = Some(config.hostname);
    url_builder
        .private_token
        .clone_from(&config.gitlab_private_token);
    let mut workerlib_args = workerlib::Arguments::base();
    workerlib_args.working_area.clone_from(&config.working_area);
    let tracker = scheduler::schedule_all(
        db_thread_1,
        &settings_thread_1,
        &workerlib_args,
        &url_builder,
    )
    .await
    .unwrap();
    let app = web::app(db, settings.clone(), tracker).await;
    let listener = TcpListener::bind(addr).await.unwrap();
    let server_future = serve(listener, app.router);
    server_future.await.expect("Failed to run server..");
}

mod tests {
    #[test]
    fn test_parse_hostname() {
        assert!(super::parse_hostname("https://archlinux.org/", false).is_err());
        assert!(super::parse_hostname("archlinux.org/", false).is_ok());
        assert!(super::parse_hostname("archlinux.org:909", false).is_ok());

        assert!(super::parse_hostname("name:secret@archlinux.org:909", false).is_ok());
        assert!(super::parse_hostname("archlinux.org:909/hello", false).is_ok());
    }
}
