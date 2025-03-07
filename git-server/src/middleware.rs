use std::sync::Arc;

use axum::{
    extract::Request,
    http::{
        header::{AUTHORIZATION, WWW_AUTHENTICATE},
        StatusCode,
    },
    middleware::Next,
    response::{IntoResponse, Response},
    Extension,
};
use axum_extra::headers::{authorization::Basic, Authorization, Header};
use rand::Rng;

use crate::Configuration;

const BASIC_AUTH_REALM: &str = "Basic realm=\"Tiny Git Forge\"";

fn unathorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(WWW_AUTHENTICATE, BASIC_AUTH_REALM)],
    )
        .into_response()
}

/// Enforce basic authorization as required by the server's configuration
pub async fn authorization(
    Extension(cfg): Extension<Arc<Configuration>>,
    request: Request,
    next: Next,
) -> Response {
    for (header, value) in request.headers() {
        tracing::debug!("{:?} = {:?}", header, value);
    }
    if let Some((username, password)) = &cfg.auth {
        let auth_header = request.headers().iter().find_map(|(header, value)| {
            if header.eq(&AUTHORIZATION) {
                let auth: Result<Authorization<Basic>, headers::Error> =
                    Authorization::decode(&mut [value.clone()].iter());
                auth.ok()
            } else {
                None
            }
        });
        match auth_header {
            Some(basic) => {
                if basic.username() == username && basic.password() == password {
                    tracing::info!("Authentication successful");
                } else {
                    return unathorized();
                }
            }
            None => return unathorized(),
        }
    }
    if let Some((start, end)) = cfg.delay {
        let sleep_time = rand::rng().random_range(start..end);
        tracing::info!("Pretending to work for {}s", sleep_time);
        tokio::time::sleep(std::time::Duration::from_secs(sleep_time)).await;
    }
    next.run(request).await
}
