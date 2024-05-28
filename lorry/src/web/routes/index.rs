use std::cmp::Ordering;

use askama::Template;
use axum::extract::State;

use crate::state_db::models::Lorry;
use crate::web::ControllerState;
use crate::web::{error::WebError, filters};

#[derive(Template)]
#[template(path = "index.html")]
pub struct Index<'a> {
    title: &'a str,
    lorries: Vec<Lorry>,
    stylesheet: &'static str,
    logo: &'static str,
}

#[axum_macros::debug_handler]
#[tracing::instrument(skip_all)]
pub(crate) async fn route(
    State(state): State<ControllerState>,
) -> Result<Index<'static>, WebError> {
    let db = state.db.clone();
    let mut lorries = db.get_all_lorries_info_simple().await?;
    // put running and ready jobs at the top of a stack for easy viewing
    lorries.sort_by(|a, b| match b.status {
        crate::state_db::models::Status::Running => Ordering::Greater,
        crate::state_db::models::Status::Ready => Ordering::Greater,
        crate::state_db::models::Status::Idle => a.last_run.cmp(&b.last_run),
    });
    Ok(Index {
        title: "",
        lorries,
        stylesheet: include_str!("../../../assets/pico.min.css"),
        logo: include_str!("../../../assets/codethink-logo.svg"),
    })
}
