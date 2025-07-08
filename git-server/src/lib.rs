use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use axum::middleware::from_fn;
use axum::routing::{self, MethodFilter};
use axum::{routing::get, Extension, Router};
use tower_http::trace::{DefaultOnResponse, TraceLayer};

mod handler;
mod middleware;
pub use handler::Error;
use tracing::{Level, Span};

#[derive(Clone)]
pub struct Configuration {
    pub root: PathBuf,
    pub address: String,
    pub auth: Option<(String, String)>,
    pub delay: Option<(u64, u64)>,
}

impl Default for Configuration {
    fn default() -> Self {
        Configuration {
            root: Path::new("repos").to_path_buf(),
            address: String::from("127.0.0.1:7878"),
            auth: None,
            delay: None,
        }
    }
}

/// Lightweight server that wraps git-http-backend to provide access to
/// git repositories over HTTP. The primary use case of this package is for
/// use in Lorry integration tests. It may, however, be generally useful.
pub struct Server(pub Configuration);

impl Server {
    pub async fn serve(&self) -> Result<(), std::io::Error> {
        let app = Router::new()
            .route("/asset.txt", get(handler::asset_handler))
            // git smart http clone
            // /(HEAD|info/refs|objects/info/.*|git-upload-pack).*$
            .route("/{name}/HEAD", get(handler::handler))
            .route("/{name}/info/refs", get(handler::handler))
            .route("/{name}/objects/info/{id}", get(handler::handler))
            .route(
                "/{name}/git-upload-pack",
                routing::on(MethodFilter::GET.or(MethodFilter::POST), handler::handler),
            )
            // Allows push access which needs to be authenticated
            .route(
                "/{name}/git-receive-pack",
                routing::on(MethodFilter::GET.or(MethodFilter::POST), handler::handler),
            )
            .layer(
                TraceLayer::new_for_http()
                    .on_request(|request: &Request<Body>, _span: &Span| {
                        tracing::info!("started {} {}", request.method(), request.uri().path())
                    })
                    .on_response(DefaultOnResponse::new().level(Level::INFO)),
            )
            .layer(from_fn(middleware::authorization))
            .layer(Extension(Arc::new(self.0.clone())));
        // run it
        let listener = tokio::net::TcpListener::bind(&self.0.address)
            .await
            .unwrap();
        println!("listening on {0}", listener.local_addr().unwrap());
        axum::serve(listener, app).await
    }
}
