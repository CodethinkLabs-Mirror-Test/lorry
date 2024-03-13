use std::{sync::Arc, sync::Mutex};

use prometheus_client::{metrics::gauge::Gauge, registry::Registry};

pub mod process_collector;

use crate::process_collector::ProcessCollector;

#[derive(Clone)]
pub struct Metrics {
    pub registry: Arc<Mutex<Registry>>,
    pub total_lorries: Gauge,
    pub total_jobs: Gauge,
}

impl Metrics {
    pub fn new(mut registry: Registry, total_lorries: Gauge, total_jobs: Gauge) -> Self {
        registry.register(
            "lorry2_total_jobs",
            "The total amount of jobs",
            total_jobs.clone(),
        );

        registry.register(
            "lorry2_total_lorries",
            "The total amount of lorries",
            total_lorries.clone(),
        );

        let process_collector = Box::new(ProcessCollector {});

        registry.register_collector(process_collector);

        Metrics {
            registry: Arc::new(Mutex::new(registry)),
            total_lorries,
            total_jobs,
        }
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new(Registry::default(), Gauge::default(), Gauge::default())
    }
}
