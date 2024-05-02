use askama::Template;
use axum::extract::{Path, State};

use crate::web::{error::WebError, filters};
use crate::ControllerState;

#[derive(Template)]
#[template(path = "job.html")]
pub struct Job {
    title: String,
    output: Vec<String>,
    exit_code: i64,
    started: i64,
    ended: Option<i64>,
    path: String,
    success: bool,
    failed: bool,
    stylesheet: &'static str,
    logo: &'static str,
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
    let raw_output = job.output.unwrap();
    let mut output: Vec<String> = Vec::new();
    for line in raw_output.split('\n') {
        output.push(line.to_string())
    }
    Ok(Job {
        title: format!("Job Status: {}", job.id),
        output,
        exit_code: job.exit_code.unwrap_or(-1),
        started: job.started,
        ended: job.ended,
        success: job.ended.is_some() && job.exit_code.is_some_and(|code| code == 0),
        failed: job.ended.is_some() && job.exit_code.is_some_and(|code| code != 0),
        path: job.path.clone(),
        stylesheet: include_str!("../../../../assets/pico.min.css"),
        logo: include_str!("../../../../assets/codethink-logo.svg"),
    })
}
