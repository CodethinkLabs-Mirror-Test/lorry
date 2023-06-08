use axum::{extract::State, Json};
use reqwest::StatusCode;

use super::state_db;

#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn purge_repo(
    State((db, app_settings)): State<(state_db::StateDatabase, super::ControllerSettings)>,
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

        (status, Json(serde_json::json!({ "error": err_msg }))).into_response()
    }
}
