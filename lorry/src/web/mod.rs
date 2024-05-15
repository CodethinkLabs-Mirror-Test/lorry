use std::{path::PathBuf, sync::Arc, sync::Mutex, time::Duration};

use axum::{
    routing::{get, post},
    Router,
};

use prometheus_client::{metrics::gauge::Gauge, registry::Registry};

use tracing::Level;

pub mod error;
pub mod filters;
pub mod routes;

use crate::downstream::Downstream;
use crate::scheduler::Tracker;
use crate::state_db::StateDatabase;

#[derive(Clone)]
/// Global controller state object used across the web application
pub struct ControllerState {
    db: Arc<StateDatabase>,
    app_settings: ControllerSettings,
    tracker: Tracker,
    metrics_registry: Arc<Mutex<Registry>>,
    total_lorries: Gauge,
    total_jobs: Gauge,
    total_lorries_errors: Gauge,
    total_jobs_errors: Gauge,
    successful_lorries: Gauge,
    successful_jobs: Gauge,
}

/// Concatenation of the major sub-components of the controller.
pub struct ControllerComponents {
    /// The server that listens on endpoints to manage minion instances.
    pub router: Router,
}

/// Settings for the creating the lorry controller server.
#[derive(Clone, Debug)]
pub struct ControllerSettings {
    /// Representation of some connection to the host of the downstream git mirrors. This could be git forge instance, a local filesystem, or something else.
    /// This is responsible for creating the downstream git mirrors for worker instances to mirror to.
    pub downstream: Downstream, //TODO as it stands, we open a session (say, of a gitlab connection) and hold it while the program runs, rather than only opening and closing when needed. Is this the best practice to follow?

    /// When the server updates its configuration, it does so by mirroring the config repository into this folder.
    pub configuration_directory: PathBuf,
    /// If provided the configuration will be cloned from the URL into the
    /// configuration_directory otherwise lorry configuration will be read
    /// directly from the configuration_directory.
    pub confgit_url: Option<String>,
    /// Inspect the branch with this name when pulling in `confgit_url` for configuration files.
    pub confgit_branch: String,

    pub confgit_update_period: Duration,

    pub log_level: Option<Level>,
    pub n_threads: usize,
    /// hostname of this system as resolved at startup
    pub hostname: String,
    /// the currently running process id
    pub current_pid: u32,
}

//TODO should DB setup be here? perhaps passed in? This breaking up just really exists for testing puposes anyway...
/// Constructs the components of a fully-functioning controller system.
/// * `db_url` - connect to a database at this location as the backing store. Currently, this can only handle SQLite database files.
/// * `app_settings` - a struct containing the parameters of the server. Note this is not a configuration of the mirrors;
///   rather, it is the data necessary to fetch the mirroring configuration later.
pub async fn app(
    pool: Arc<StateDatabase>,
    app_settings: ControllerSettings,
    tracker: Tracker,
) -> ControllerComponents {
    let total_lorries: Gauge = Gauge::default();
    let total_jobs: Gauge = Gauge::default();
    let total_lorries_errors: Gauge = Gauge::default();
    let total_jobs_errors: Gauge = Gauge::default();
    let successful_lorries: Gauge = Gauge::default();
    let successful_jobs: Gauge = Gauge::default();

    let mut metrics_registry: Registry = Registry::default();

    metrics_registry.register(
        "lorry2_total_jobs",
        "The total amount of jobs",
        total_jobs.clone(),
    );

    metrics_registry.register(
        "lorry2_total_lorries",
        "The total amount of lorries",
        total_lorries.clone(),
    );

    metrics_registry.register(
        "lorry2_total_jobs_errors",
        "The total amount of failed jobs",
        total_jobs_errors.clone(),
    );

    metrics_registry.register(
        "lorry2_total_lorries_errors",
        "The total amount of lorries in a failed state",
        total_lorries_errors.clone(),
    );

    metrics_registry.register(
        "lorry2_successful_lorries",
        "The total amount of successful mirrors",
        successful_lorries.clone(),
    );

    metrics_registry.register(
        "lorry2_successful_jobs",
        "The total amount of successful jobs",
        successful_jobs.clone(),
    );

    let state = ControllerState {
        db: pool,
        app_settings,
        tracker,
        metrics_registry: Arc::new(Mutex::new(metrics_registry)),
        total_lorries,
        total_jobs,
        total_lorries_errors,
        total_jobs_errors,
        successful_lorries,
        successful_jobs,
    };

    let asset_router = Router::new()
        .route("/pico.min.css", get(routes::assets::get_styles::get))
        .route("/codethink-logo.svg", get(routes::assets::get_logo::get));

    let router = Router::new()
        .route("/", get(routes::index::route))
        .route("/config", get(routes::read_config::route))
        .route("/debug", get(routes::debug::route))
        .route("/spec/*name", get(routes::read_spec::route))
        .route("/jobs/*name", get(routes::read_jobs::get))
        .route("/jobs/*name", post(routes::read_jobs::post))
        .route("/job/:job_id", get(routes::read_job::route))
        .route(
            routes::list_lorries::PATH,
            get(routes::list_lorries::list_all_lorries),
        )
        .route(
            routes::list_jobs::PATH,
            get(routes::list_jobs::list_all_jobs),
        )
        .route(
            routes::purge_repo::PATH,
            post(routes::purge_repo::purge_repo),
        )
        .route(
            routes::health_check::PATH,
            get(routes::health_check::health_check),
        )
        .route(routes::metrics::PATH, get(routes::metrics::metrics))
        .nest("/assets", asset_router)
        .with_state(state);

    ControllerComponents { router }
}
