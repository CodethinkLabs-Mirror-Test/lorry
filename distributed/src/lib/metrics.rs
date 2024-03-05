use axum::{extract::State, response::IntoResponse};

use prometheus_client::encoding::text::encode;

pub const PATH: &str = "/1.0/metrics";

/// Check that all the components of the controller are working properly
#[axum_macros::debug_handler]
#[tracing::instrument(skip_all)]
pub(crate) async fn metrics(
    State(state): State<super::ControllerState>,
) -> Result<String, MetricsError> {
    let mut body = String::new();
    let encoded = encode(&mut body, &state.metrics_registry);
    match encoded {
        Ok(()) => Ok(body),
        Err(err) => Err(err.into()),
    }
}

#[derive(thiserror::Error, Debug)]
pub(crate) enum MetricsError {
    #[error("Unable to encode metrics: {0}")]
    EncodeError(#[from] std::fmt::Error),
}

impl IntoResponse for MetricsError {
    fn into_response(self) -> axum::response::Response {
        tracing::error!(endpoint =%PATH, "Metrics failed: {self}");
        (http::StatusCode::INTERNAL_SERVER_ERROR, self).into_response()
    }
}
