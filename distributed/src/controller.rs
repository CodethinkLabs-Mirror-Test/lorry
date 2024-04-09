use std::{net::SocketAddr, path::PathBuf};

use axum::serve;
use clap::{arg, Parser};
use tokio::net::TcpListener;
use tracing::Level;

use distributed::config::controller::load;
use distributed::downstream::DownstreamSetup;
use distributed::{web, web::ControllerSettings};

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

#[tokio::main]
async fn main() {
    let args = ControllerCommandLineArguments::parse();

    let config_path = args.config_file.unwrap_or("controller.conf".into());
    let config = match load(config_path.as_path()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("failed to load controller config:\n{err}");
            return;
        }
    };

    // only gitlab is currently supported
    let downstream = async_convert::TryInto::<distributed::downstream::Downstream>::try_into(
        DownstreamSetup::Gitlab {
            hostname: config.hostname,
            downstream_visibility: config.visibility,
            private_token: config.gitlab_private_token,
            insecure: config.gitlab_insecure_http,
        },
    )
    .await
    .expect("could not connect to downstream");
    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let app = web::app(
        &config.state_db,
        ControllerSettings {
            downstream,
            configuration_directory: config.configuration_directory,
            confgit_url: config.confgit_url,
            confgit_branch: config.confgit_branch,
            confgit_update_period: config.confgit_update_period.into(),
            remove_ghost_period: config.remove_ghost_period.into(),
            log_level: Some(config.log_level),
        },
    )
    .await;
    tracing::subscriber::set_global_default(app.logger).unwrap();
    let listener = TcpListener::bind(addr).await.unwrap();
    let server_future = serve(listener, app.router);
    let db_writer_handler = app.writer;
    server_future.await.expect("Failed to run server..");
    db_writer_handler.await.expect("Failed to run logger");
}
