use std::path::PathBuf;

use axum::{routing::post, Router};

use sqlx::migrate::MigrateDatabase;

mod give_job;
pub mod state_db;
mod update_lorry_status;

//TODO make these pub(crate) instead and figure out which types specifically need to be made public
pub mod comms;
pub mod downstream;
pub(crate) mod hosts;
pub mod list_lorries;
pub mod minion;
pub mod purge_repo;
pub mod read_config; //TODO it's pub so we can test, find a way to make this non-pub again
pub(crate) mod upstream;
//pub(crate) mod controller_status;

use comms::Communication;

//TODO should DB setup be here? This breaking up just really exists for testing puposes anyway...
pub async fn app(db_url: &str, app_settings: ControllerSettings) -> Router {
    if !sqlx::Sqlite::database_exists(db_url).await.unwrap() {
        sqlx::Sqlite::create_database(db_url).await.unwrap();
    }

    let pool = state_db::StateDatabase::connect(db_url)
        .await
        .expect("Could not connect to the database");

    tracing::info!("finished connecting to DB");
    //TODO our POST requests use JSON for the body. This is not the same as the python version, as urlencode does not make JSON.
    Router::new()
        .route(
            comms::StatusUpdate::PATH,
            post(update_lorry_status::update_lorry_status),
        )
        .route(comms::JobRequest::PATH, post(give_job::give_job_to_worker))
        .route("/1.0/read-configuration", post(read_config::read_config))
        .route("/1.0/list-lorries", post(list_lorries::list_all_lorries))
        .route("/1.0/purge", post(purge_repo::purge_repo))
        .with_state((pool, app_settings))

    //TODO shouldn't I change the 1.0's to 2.0's, given this is, well, Lorry 2? Or even drop them all together?
}

#[derive(Clone, Debug)]
pub struct ControllerSettings {
    pub git_server_type: downstream::DownstreamType, //TODO what if we held the connection to the downstream itself, do we need to keep reopening it and closing it?

    pub local_base_directory: std::path::PathBuf, //TODO is this an Optional?

    ///if true, do real git operations n the config dir. Otherwise, don't do any git operations and just what is there (??????)
    pub debug_real_confgit: bool,

    pub configuration_directory: PathBuf,

    ///URL the configuartions are stored at
    pub confgit_url: String, //TODO make it a URL type?

    ///brnahc of the repo containng the config
    pub confgit_branch: String,
}
