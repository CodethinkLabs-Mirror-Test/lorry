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
}

#[tracing::instrument(skip_all)]
pub(crate) async fn route(
    State(state): State<ControllerState>,
) -> Result<Index<'static>, WebError> {
    let lorries = state.db.get_all_lorries_info_simple().await?;
    Ok(Index {
        title: "Mirrors",
        lorries,
        stylesheet: include_str!("../../../../assets/pico.min.css"),
        logo: include_str!("../../../../assets/codethink-logo.svg"),
    })
}
