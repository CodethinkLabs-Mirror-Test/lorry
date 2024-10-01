use askama::Template;
use axum::extract::{Path, State};

use crate::state_db::models::JobStatus;
use crate::web::ControllerState;
use crate::web::{error::WebError, filters};

/// FIXME: cleanup implementation with an enum
fn clean_message(msg: &str) -> String {
    let mut clean = String::new();
    let mut split = msg.split('\t');
    split.next();
    split.next();
    for chunk in split {
        clean.push_str(chunk)
    }
    clean
}

#[derive(Template)]
#[template(path = "job.html")]
pub struct Job {
    title: String,
    output: String,
    exit_code: Option<i64>,
    started: i64,
    ended: Option<i64>,
    path: String,
    status: JobStatus,
    stylesheet: &'static str,
    logo: &'static str,
    n_refs: usize,
    refs: Vec<(String, bool, String)>,
}

#[tracing::instrument(skip_all)]
pub(crate) async fn route(
    State(state): State<ControllerState>,
    Path(job_id): Path<i64>,
) -> Result<Job, WebError> {
    let job = state
        .db
        .get_job_by_id(job_id)
        .await?
        .ok_or(WebError::NotFound(format!("{}", job_id)))?;
    let refs = state.db.get_job_refs(job.id).await?;
    Ok(Job {
        title: format!("Job Status: {}", job.id),
        output: job.output.unwrap_or_default(),
        exit_code: job.exit_code,
        started: job.started,
        ended: job.ended,
        path: job.path.clone(),
        status: job.status,
        stylesheet: include_str!("../../../assets/pico.min.css"),
        logo: include_str!("../../../assets/codethink-logo.svg"),
        n_refs: refs.len(),
        refs: refs
            .iter()
            .map(|r| (r.name.clone(), r.successful, clean_message(&r.message)))
            .collect(),
    })
}
