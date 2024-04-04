use askama::Template;
use axum::extract::{Path, State};

use crate::state_db::models::Job;
use crate::web::{error::WebError, filters};
use crate::ControllerState;

#[derive(Template)]
#[template(path = "jobs.html")]
pub struct Jobs<'a> {
    title: &'a str,
    stylesheet: &'static str,
    logo: &'static str,
    name: String,
    jobs: Vec<Job>,
}

#[tracing::instrument(skip_all)]
pub(crate) async fn route(
    State(state): State<ControllerState>,
    Path(name): Path<String>,
) -> Result<Jobs<'static>, WebError> {
    let jobs = state.db.get_mirror_jobs(&name).await?;
    Ok(Jobs {
        title: "Job History",
        name: name.clone(),
        stylesheet: include_str!("../../../../assets/pico.min.css"),
        logo: include_str!("../../../../assets/codethink-logo.svg"),
        jobs,
    })
}
