use askama::Template;
use axum::extract::State;

use crate::web::{error::WebError, filters};
use crate::ControllerState;

#[derive(Template)]
#[template(path = "debug.html")]
pub struct Index<'a> {
    title: &'a str,
    stylesheet: &'static str,
    logo: &'static str,
    threads: Vec<(String, String)>,
}

fn read_threads(state: ControllerState) -> Vec<(String, String)> {
    let mut threads: Vec<(String, String)> = Vec::with_capacity(10);
    let tracker = state.tracker.read().unwrap();
    for (key, value) in tracker.iter() {
        let name = format!("{:?}", key);
        let state = format!("{:?}", value);
        threads.push((name, state));
    }
    threads
}

#[axum_macros::debug_handler]
#[tracing::instrument(skip_all)]
pub(crate) async fn route(
    State(state): State<ControllerState>,
) -> Result<Index<'static>, WebError> {
    let threads = read_threads(state.clone());
    Ok(Index {
        title: "Debug",
        threads,
        stylesheet: include_str!("../../../../assets/pico.min.css"),
        logo: include_str!("../../../../assets/codethink-logo.svg"),
    })
}
