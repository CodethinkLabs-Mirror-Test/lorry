use super::comms;

use super::state_db;
use axum::{extract::State, http::StatusCode, Json};

#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn list_all_lorries(
    State((db, app_settings)): State<(state_db::StateDatabase, super::ControllerSettings)>,
) -> Json<Result<Vec<LorryResult>, ListAllLorriesAsJsonError>> {
    get_all_lorries(db, app_settings)
        .await
        .map_err(ListAllLorriesAsJsonError::DBError)
        .into()
}
#[derive(thiserror::Error, Debug, serde::Serialize)]
pub(crate) enum ListAllLorriesAsJsonError {
    #[serde(serialize_with = "super::dump_debug")]
    #[error("Error occurred during database operation")]
    DBError(#[from] sqlx::Error),
}

impl axum::response::IntoResponse for ListAllLorriesAsJsonError {
    fn into_response(self) -> axum::response::Response {
        let (status, err_msg) = match self {
            ListAllLorriesAsJsonError::DBError(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Database operation getting the jobs failed: {}", e),
            ),
        };

        tracing::error!("Error at giving job: {}", err_msg);

        (status, Json(serde_json::json!({ "error": err_msg }))).into_response()
    }
}

pub(crate) async fn list_all_lorries_pretty(
    State((db, app_settings)): State<(state_db::StateDatabase, super::ControllerSettings)>,
) -> () {
    todo!("How do I return HTML: I assume I need to make a template but not 100% sure how to do that and this is not a priority")
}

//TODO why am I copying around a struct nigh-identical to LorryEntry... largely becuase I haven't committed to which fields should or should not be shown so I guess I'll just show all of them!
#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct LorryResult {
    pub path: String,
    pub name: String,
    pub spec: workerlib::LorrySpec,
    pub from_trovehost: String,
    pub from_path: String,
    pub running_job: Option<i64>,
    pub last_run: comms::TimeStamp,
    pub interval: comms::Interval,
    pub lorry_timeout: comms::Interval,
    pub last_run_results: comms::JobExitStatus,
    pub last_run_output: Option<String>, //TODO this is rather tied to last_run results, try to fold them together. We can't just add a Srting field to `comms::JobExitStatus` because that would mean the minion has to send its log inside the output field; but the logs are *partial* so it's a little counter to the intention of what this type means
    pub purge_before: comms::TimeStamp,
}

#[tracing::instrument]
async fn get_all_lorries(
    db: state_db::StateDatabase,
    app_settings: super::ControllerSettings,
) -> Result<Vec<LorryResult>, sqlx::Error> {
    //let now = db.get_current_time().await;
    Ok(db
        .get_all_lorries_info()
        .await?
        .into_iter()
        .map(|l| LorryResult {
            path: l.path,
            name: l.lorry_name,
            spec: l.lorry_spec,
            from_trovehost: l.from_trovehost,
            from_path: l.from_path,
            running_job: l.running_job,
            last_run: l.last_run,
            interval: l.interval,
            lorry_timeout: l.lorry_timeout,
            last_run_results: l.last_run_results,
            last_run_output: l.last_run_error,
            purge_before: l.purge_before,
        })
        .collect::<Vec<_>>())
}
