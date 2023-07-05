use std::{net::SocketAddr, path::PathBuf};

use clap::{arg, Parser};

//TODO Could use a rewrite on the doc comments here, given they are printed to the user when they ask for --help
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct ControllerArguments {
    ///use this file as the state database
    #[arg(long = "statedb")]
    state_db: String, //TODO this could be a URL or a path, can we enforce this?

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

    let db_url = args.state_db; //TODO allow DB to be configurable: i.e could be SQLite, could be Postgres
                                //TODO fetch this from the enviroement vars or .env file rather than just the CLI.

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
    let app = distributed::app(&db_url, settings).await;
    let server_future = axum::Server::bind(&addr).serve(app.router.into_make_service());
    let db_writer_handler = app.writer;
    server_future.await.expect("Failed to run server..");
    //TODO run the logger future too
}
