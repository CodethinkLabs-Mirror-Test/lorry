use std::{sync::Arc, sync::Mutex};

use axum::Router;

use prometheus_client::{metrics::gauge::Gauge, registry::Registry};
use state_db::StateDatabase;

/// Operations for the backing database
pub mod state_db;

/// Send mirror specifications to minion instances to carry out.
mod give_job;

/// Receive updates on how a job is going, including receiving logs from the minion program denoting mirror status.
mod update_lorry_status;

//TODO make these pub(crate) instead and figure out which types specifically need to be made public
/// Common types used for communications between controller and minion.
pub mod comms;

/// Link to downstream mirror hosts. Used to manage the hosts, for example, creating empty repositories to mirror to.
pub mod downstream;

/// Specific implementations of downstream operations for different downstream hosts.
pub mod hosts;

/// Program that requests work from the controller application and carries out mirroring tasks appropriately.
pub mod minion;

/// Update the controller's configuration by reading from the external configuration repository.
pub mod read_config; //TODO it's only pub so we can test, find a way to make this non-pub again

/// Mark jobs that have been running for too long as not running, to allow them to be scheduled again.
pub mod remove_ghost_jobs;

pub mod config;
pub mod scheduler;
pub mod web;

use crate::web::ControllerSettings;

#[derive(Clone)]
/// Global controller state object used across the web application
pub struct ControllerState {
    db: Arc<StateDatabase>,
    app_settings: ControllerSettings,
    tracker: scheduler::Tracker,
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

//TODO place this in some common functions module
/// This is used so we can return sqlx::Error s wrapped nicely as a JSON value in our errors.
pub(crate) fn dump_debug<S>(val: impl std::fmt::Debug, s: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    s.serialize_str(&format!("{:?}", val))
}
