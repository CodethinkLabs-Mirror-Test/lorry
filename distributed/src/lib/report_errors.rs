use std::sync::Arc;

use axum::extract::State;

pub const PATH: &str = "/1.0/errors";
#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn report_errors(
    State((db, app_settings)): State<(
        Arc<super::state_db::StateDatabase>,
        super::ControllerSettings,
    )>,
) -> Result<axum::Json<Vec<super::ErrorLog>>, ErrorReportError> {
    let r = db.fetch_errors().await?.into();
    Ok(r)
}

#[derive(thiserror::Error, Debug)]
pub(crate) enum ErrorReportError {
    #[error("Error occurred during database operation")]
    DBOperationError(#[from] sqlx::Error),
}

impl axum::response::IntoResponse for ErrorReportError {
    fn into_response(self) -> axum::response::Response {
        let (status, err_msg) = match self {
            ErrorReportError::DBOperationError(e) => (
                http::StatusCode::INTERNAL_SERVER_ERROR,
                format!("Database operation getting errors failed: {}", e),
            ),
        };

        tracing::error!(endpoint = %PATH, "Error at listing errors: {}", err_msg);

        (status, err_msg).into_response()
    }
}
