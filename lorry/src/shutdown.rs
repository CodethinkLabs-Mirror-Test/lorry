//! Shutdown Lorry gracefully when SIGINT, SIGTERM or a function signals
//! shutdown.
//!
//! ShutdownHandle takes an array of join handles and an associated
//! cancellation token. Cancels worker, scheduler, configReader and poller
//! threads.

use tokio::sync::mpsc::Receiver;

use tokio::{
    signal::unix::{signal, SignalKind},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

// TODO: This can be reworked so that a CancellationToken is referenced to a
// respective JoinHandle but for now I see no reason to add this
pub struct ShutdownHandle {
    pub handles: Vec<JoinHandle<()>>,
    pub cancellation_tokens: Vec<CancellationToken>,
    pub trigger: Receiver<String>,
}

impl ShutdownHandle {
    /// Shutdown Lorry2
    ///
    /// 1. Log the number of running tokio tasks
    /// 2. Call [`CancellationToken::cancel()`] on each [`CancellationToken`]
    /// 3. Wait for all tasks to end
    pub async fn shutdown(self) {
        tracing::warn!("shutting down scheduler threads");
        tracing::trace!(
            "running threads: {}",
            self.handles
                .iter()
                .filter(|handle| !handle.is_finished())
                .count()
        );
        tracing::trace!("cancelling {} tokens", self.cancellation_tokens.len());
        self.cancellation_tokens
            .iter()
            .for_each(|token| token.cancel());
        futures::future::join_all(self.handles).await;
    }
}

/// Gracefully shutdown the axum server when a signal is received
pub async fn graceful_shutdown(mut shutdown_func: ShutdownHandle) {
    let mut interrupt_future =
        signal(SignalKind::interrupt()).expect("Failed to setup interrupt signal");
    let mut terminate_future =
        signal(SignalKind::terminate()).expect("Failed to setup terminate signal");

    tokio::select! {
        _ = interrupt_future.recv() => {},
        _ = terminate_future.recv() => {},
        error = shutdown_func.trigger.recv() => tracing::error!("Caught Error: {}", error.unwrap()),
    }

    tracing::info!("caught interrupt, shutting down lorry, peacefully.");
    shutdown_func.shutdown().await;
}

// TODO: Due to the nature of graceful shutdown it is still possible
// to panic lorry if an interrupt is caught during a mirror operation.
