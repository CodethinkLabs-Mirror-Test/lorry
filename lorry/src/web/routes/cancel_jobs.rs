use crate::web::ControllerState;
use crate::{state_db::models::JobStatus, web::error::WebError};
use axum::{
    extract::{Path, State},
    response::Redirect,
};

/// Handle a POST request to `jobs/cancel/{job-path}`
///
/// Pulls [running_job](crate::state_db::LorryEntry) by name
/// to determine if a job exists for a Lorry. If it does pull the associated
/// [Job](crate::state_db::models::Job) by ID and update `jobs.cancelled`
/// field to true.
pub(crate) async fn handle_post_cancel_job_by_name(
    State(state): State<ControllerState>,
    Path(name): Path<String>,
) -> Result<Redirect, WebError> {
    let path = crate::comms::LorryPath::new(name.clone());
    let lorry = state.db.get_lorry_info(&path).await?;
    // Pull running job ID from lorry
    if let Some(current_job) = lorry.running_job {
        state.db.cancel_job_by_id(current_job).await?;
        tracing::info!("user is requesting to kill Job: {}", current_job);
    } else {
        tracing::info!("Lorry: {} is not running and cannot be cancelled", path);
    }
    Ok(Redirect::to(format!("/jobs/{}", name).as_ref()))
}
