//!
//! Shutdown utility
//!

use tokio::{
    signal::unix::{signal, SignalKind},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

/// Handle SIGINT and SIGTERM
pub async fn graceful_shutdown(shutdown_func: ShutdownHandle) {
    let mut interrupt_future =
        signal(SignalKind::interrupt()).expect("Failed to setup interrupt signal");
    let mut terminate_future =
        signal(SignalKind::terminate()).expect("Failed to setup terminate signal");

    tokio::select! {
        _ = interrupt_future.recv() => { tracing::debug!("Caught SIGINT")  },
        _ = terminate_future.recv() => { tracing::debug!("Caught SIGTERM") },
    }

    tracing::info!("caught interrupt, shutting down lorry, peacefully.");
    shutdown_func.shutdown().await;
}

/// Handles the shutdown of all running threads
///
/// All components and workers have an associated cancellation token used to
/// signal shutdown. Currently, components cannot be targetted for shutdown -
/// all components must be shutdown simultaneously.
///
/// Components shutdown:
///
/// * Job Poller
/// * Workers
/// * DB recorder
/// * Config reader
/// * Scheduler
pub struct ShutdownHandle {
    pub handles: Vec<JoinHandle<()>>,
    pub cancellation_tokens: Vec<CancellationToken>,
}

impl ShutdownHandle {
    /// Shutdown Lorry2
    ///
    /// 1. Log the number of running tokio tasks
    /// 2. Call [`CancellationToken::cancel()`] on each [`CancellationToken`]
    /// 3. Wait for all tasks to end
    #[tracing::instrument(name = "shutdown", skip_all, fields(num_threads))]
    pub async fn shutdown(self) {
        let num_threads = self
            .handles
            .iter()
            .filter(|handle| !handle.is_finished())
            .count();
        tracing::Span::current().record("num_threads", num_threads);
        tracing::warn!("shutting down scheduler threads");

        tracing::trace!("running threads: {}", num_threads);
        tracing::trace!("cancelling {} tokens", self.cancellation_tokens.len());
        self.cancellation_tokens
            .iter()
            .for_each(|token| token.cancel());
        futures::future::join_all(self.handles).await;
    }
}
