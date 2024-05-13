use askama::Template;
use axum::extract::State;

use crate::state_db::models::Lorry;
use crate::web::{error::WebError, filters};
use crate::ControllerState;

#[derive(Template)]
#[template(path = "mirror-table.html")]
pub struct MirrorTable {
    lorries: Vec<Lorry>,
}

#[tracing::instrument(skip_all)]
pub(crate) async fn route(State(state): State<ControllerState>) -> Result<MirrorTable, WebError> {
    let lorries = state.db.get_all_lorries_info_simple().await?;
    Ok(MirrorTable { lorries })
}
