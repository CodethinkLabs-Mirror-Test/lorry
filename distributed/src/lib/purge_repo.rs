use std::sync::Arc;

use axum::{extract::State, Json};
use reqwest::StatusCode;

pub const PATH: &'static str = "/1.0/purge";

use super::state_db;

#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn purge_repo(
    State((db, app_settings)): State<(Arc<state_db::StateDatabase>, super::ControllerSettings)>,
    Json(path): Json<String>,
) -> Result<Json<String>, PurgeError> {
    db.set_repo_to_purge(path.as_str()).await?;

    Ok("Repo has been marked for deletion from local systems"
        .to_string()
        .into())
}

#[derive(thiserror::Error, Debug)]
pub enum PurgeError {
    #[error(transparent)]
    DBOperationFailed(#[from] sqlx::Error),
}

impl axum::response::IntoResponse for PurgeError {
    fn into_response(self) -> axum::response::Response {
        let (status, err_msg) = match self {
            PurgeError::DBOperationFailed(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("DB transaction failed: {}", e),
            ),
        };

        tracing::error!(
            endpoint =%PATH,
            "Failed to set this repo to be deleted from disks: {}",
            err_msg
        ); //TODO get the path of the lorry that was accessed, so that the DB logger will also know
           //Then again, this would be called from the purge_repo span
           //Yes but it won't be logged to the `from_path` field in the DB

        (status, err_msg).into_response()
    }
}
