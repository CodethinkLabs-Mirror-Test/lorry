use askama::Template;
use axum::extract::State;

use crate::state_db::models::Lorry;
use crate::web::{error::WebError, filters};
use crate::ControllerState;

#[derive(Template)]
#[template(path = "index.html")]
pub struct Index<'a> {
    title: &'a str,
    lorries: Vec<Lorry>,
    stylesheet: &'static str,
    logo: &'static str,
    threads: Vec<(String, String)>,
}

#[axum_macros::debug_handler]
#[tracing::instrument(skip_all)]
pub(crate) async fn route(
    State(state): State<ControllerState>,
) -> Result<Index<'static>, WebError> {
    let tracker = state.tracker.clone();
    let x = tracker.read().unwrap();
    let mut threads: Vec<(String, String)> = Vec::with_capacity(10);
    /*
    for (key, value) in tracker.iter() {
        let name = format!("{:?}", key);
        let state = format!("{:?}", value);
        threads.push((name, state));
    };
    */
    let db = state.db.clone();
    let lorries = db.get_all_lorries_info_simple().await?;
    Ok(Index {
        title: "Mirrors",
        threads,
        lorries,
        stylesheet: include_str!("../../../../assets/pico.min.css"),
        logo: include_str!("../../../../assets/codethink-logo.svg"),
    })
}
