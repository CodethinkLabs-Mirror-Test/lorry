use axum::{http::header::CONTENT_TYPE, response::IntoResponse};

#[tracing::instrument(skip_all)]
pub(crate) async fn get() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "image/svg+xml")],
        include_str!("../../../../assets/codethink-logo.svg").to_string(),
    )
}
