use std::path::PathBuf;

use axum::{
    routing::{get, post},
    Router,
};

use sqlx::migrate::MigrateDatabase;

pub mod give_job;
pub mod state_db;
mod update_lorry_status;

//TODO make these pub(crate) instead and figure out which types specifically need to be made public
pub mod comms;
pub mod downstream;
pub mod hosts;
pub mod list_jobs;
pub mod list_lorries;
pub mod minion;
pub mod purge_repo;
pub mod read_config; //TODO it's pub so we can test, find a way to make this non-pub again
pub mod remove_ghost_jobs;
pub(crate) mod upstream;
pub(crate) mod report_errors;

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
        .route("/1.0/read-configuration", get(read_config::read_config))
        .route("/1.0/list-lorries", get(list_lorries::list_all_lorries))
        .route("/1.0/list-jobs", get(list_jobs::list_all_jobs))
        .route("/1.0/purge", post(purge_repo::purge_repo))
        .route(
            "/1.0/remove-ghost-jobs",
            get(remove_ghost_jobs::remove_ghost_jobs),
        )
        .route("/1.0/errors", get(report_errors::report_errors))
        .with_state((pool, app_settings))
    // TODO try to convert some more of these to GET as they don't accept any data from the client
    //TODO shouldn't I change the 1.0's to 2.0's, given this is, well, Lorry 2? Or even drop them all together?
}

#[derive(Clone, Debug)]
pub struct ControllerSettings {
    pub downstream: downstream::Downstream, //TODO as it stands, we open a session (say, of a gitlab connection) and hold it while the program runs, rather than only opening and closing when needed. Is this the best practice to follow?

    pub configuration_directory: PathBuf,

    ///URL the configuartions are stored at
    pub confgit_url: String, //TODO make it a URL type?

    ///branch of the repo containing the config
    pub confgit_branch: String,
}

//TODO place this in some common functions module
/// This is used so we can return sqlx::Error s wrapped nicely as a JSON value
pub(crate) fn dump_debug<S>(val: impl std::fmt::Debug, s: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    s.serialize_str(&format!("{:?}", val))
}
