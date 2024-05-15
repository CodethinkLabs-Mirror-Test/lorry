use axum::{http::header::CONTENT_TYPE, response::IntoResponse};

#[tracing::instrument(skip_all)]
pub(crate) async fn get() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "text/css")],
        include_str!("../../../../assets/pico.min.css").to_string(),
    )
}
