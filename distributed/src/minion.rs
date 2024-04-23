use std::{path::PathBuf, process::ExitCode, time::Duration};

use clap::Parser;
use tracing::{error, Level};

use distributed::config::worker::load;
use distributed::minion::WorkerArguments;
use workerlib::Arguments;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
/// Lorry worker
struct MinionCommandLineArgs {
    /// path to a configuration file
    #[arg(long = "config")]
    config_file: Option<PathBuf>,
    #[arg(long = "level")]
    /// logging level
    pub log_level: Option<Level>,
}

#[tokio::main]
pub async fn main() -> ExitCode {
    let args = MinionCommandLineArgs::parse();
    let config_path = args.config_file.unwrap_or("controller.conf".into());
    let config = load(config_path.as_path()).unwrap();

    tracing_subscriber::fmt()
        .with_file(true)
        .with_line_number(true)
        .with_max_level(args.log_level.unwrap_or(config.log_level))
        .compact()
        .try_init()
        .ok();

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();

    distributed::minion::work(
        WorkerArguments {
            mirroring_settings: Arguments {
                working_area: config.working_area.expect("working area is set"),
                pull_only: config.pull_only.unwrap_or(false),
                verbose_logging: config.log_level == Level::DEBUG,
                repack: config.repack.unwrap_or(true),
                keep_multiple_backups: config.keep_multiple_backups.unwrap_or(false),
                push_options: config.push_options.unwrap_or_default(),
                check_ssl_certificates: config.check_certs.unwrap_or(true),
                transmitter: tx,
                maximum_redirects: config.maximum_redirects.unwrap_or(0),
                log_level: Some(config.log_level),
                force_push: config.force_push,
            },
            controller_address: config
                .controller_address
                .expect("controller address is set"),
            username: config.username,
            private_token: config.private_token,
            host_name: config.host_name,
            port: config.port,
            controller_timeout: Duration::from_secs(config.sleep),
            sleep: Duration::from_secs(config.sleep),
        },
        &mut rx,
    )
    .await;
    error!("Minion seems to have crashed");
    ExitCode::FAILURE
}
