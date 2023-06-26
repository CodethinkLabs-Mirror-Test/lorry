use std::sync::Arc;

use axum::extract::State;

#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn report_errors(
    State((db, app_settings)): State<(
        Arc<super::state_db::StateDatabase>,
        super::ControllerSettings,
    )>,
) -> () {
    todo!()
}
