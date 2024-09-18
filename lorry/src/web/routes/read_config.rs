use askama::Template;
use axum::extract::State;
use serde_yaml::to_string;

use crate::read_config::resolve;
use crate::web::error::WebError;
use crate::web::ControllerState;

#[derive(Template)]
#[template(path = "config.html")]
pub struct Spec<'a> {
    title: &'a str,
    stylesheet: &'static str,
    logo: &'static str,
    resolved: String,
}

#[tracing::instrument(skip_all)]
pub(crate) async fn route(State(state): State<ControllerState>) -> Result<Spec<'static>, WebError> {
    let configs = resolve(&state.app_settings.configuration_directory)
        .map_err(|e| WebError::Message(e.to_string()))?;
    let resolved = to_string(&configs).unwrap();
    Ok(Spec {
        stylesheet: include_str!("../../../assets/pico.min.css"),
        logo: include_str!("../../../assets/codethink-logo.svg"),
        title: "Configuration",
        resolved,
    })
}
