use std::{net::SocketAddr, path::PathBuf};

use clap::{arg, Parser};

//TODO Could use a rewrite on the doc comments here, given they are printed to the user when they ask for --help
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct ControllerArguments {
    ///use this file as the state database
    #[arg(long = "statedb")]
    state_db: PathBuf, //TODO should this be a PathBuf and not just a string? Otherwise we can't specifty a remote DB i.e the postgres one we want ot use

    /// Local directory that contains lorry config files
    #[arg(long = "configuration-directory", default_value = ".")]
    configuration_directory: PathBuf,

    ///Get the configuration git repo from this git URL; it will be mirrored to `configuration-directory`
    #[arg(long = "confgit-url")]
    confgit_url: String, //TODO use a URL?


    /// The branch of the configuration git repo that will be checked for the configuration files
    #[arg(long = "confgit-branch")]
    confgit_branch: String,

   
    #[command(subcommand)]
    downstream: distributed::downstream::DownstreamSetup,

    /// Controller listens on this port number
    #[arg(long = "port", default_value_t = 3000)]
    port: u16,
}

#[tokio::main]
async fn main() {
    let args = ControllerArguments::parse();

    tracing_subscriber::fmt()
        .with_span_events(
            tracing_subscriber::fmt::format::FmtSpan::NEW
                | tracing_subscriber::fmt::format::FmtSpan::CLOSE,
        )
        .with_file(true)
        .with_line_number(true)
        .with_max_level(tracing::Level::DEBUG)
        .without_time()
        .compact()
        .try_init()
        .ok();

    work(args).await
}

pub(crate) async fn work(args: ControllerArguments) {
    let db_url = "sqlite:lorries.db"; //TODO allow DB to be configurable: i.e could be SQLite, could be Postgres
                                      //TODO fetch this from the enviroement vars or .env file
                                      //TODO set this from args.state_db.

    let settings: distributed::ControllerSettings = distributed::ControllerSettings {
        downstream: async_convert::TryInto::<distributed::downstream::Downstream>::try_into(
            args.downstream,
        )
        .await
        .expect("Could not connect to downstream"),
        configuration_directory: args.configuration_directory,
        confgit_url: args.confgit_url,
        confgit_branch: args.confgit_branch,
    };

    let addr = SocketAddr::from(([127, 0, 0, 1], args.port));
    let app = distributed::app(db_url, settings).await.into_make_service();
    let server_future = axum::Server::bind(&addr).serve(app);

    //TODO run this is parallel with the icinga2 monitoring task
    server_future.await.expect("Failed to run server..");
}
