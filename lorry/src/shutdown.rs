//! Shutdown Lorry gracefully when either SIGINT or SIGTERM is caught.
//!
//! ShutdownHandle takes an array of join handles and an associated
//! cancellation token. Cancels worker, scheduler, configReader and poller
//! threads.
//!
//! A single interrupt signals graceful shutdown, wait for all git operations
//! to complete and close workers if they are idle.
//!
//! Multiple interrupts signals force shutdown which aborts all tasks regardless
//! of state. Expect Lorry to panic.

use std::collections::HashMap;

use crate::{
    scheduler::{Tracker, CONFIG_READER_ID, POLLER_ID},
    worker::{State, ThreadId},
};
use tokio::{
    signal::unix::{signal, SignalKind},
    sync::mpsc::{self, Receiver, Sender},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

#[derive(thiserror::Error, Debug)]
enum Error {
    #[error("Failed to cancel id: {0}")]
    Cancellation(usize),
}
trait Cancel: Send + Sync {
    fn cancel(&self, id: usize) -> Result<(), Error>;

    fn cancel_all(&self);
}

impl Cancel for HashMap<ThreadId, CancellationToken> {
    /// Cancel a tracked running task
    fn cancel(&self, id: usize) -> Result<(), Error> {
        self.get(&ThreadId(id))
            .ok_or(Error::Cancellation(id))?
            .cancel();
        Ok(())
    }

    /// Cancel all tasks
    fn cancel_all(&self) {
        self.iter().for_each(|(_, token)| token.cancel());
    }
}

pub struct ShutdownHandle {
    pub handles: Vec<JoinHandle<()>>,
    pub cancellation_tokens: HashMap<ThreadId, CancellationToken>,
    pub tracker: Tracker,
}

impl ShutdownHandle {
    fn get_num_threads(&self) -> usize {
        self.handles
            .iter()
            .filter(|handle| !handle.is_finished())
            .count()
    }
    /// Shutdown Lorry2
    ///
    /// 1. Log the number of running tokio tasks
    /// 2. Cancel Job Poller and Config Reader components
    /// 3. Spawns a task which waits for all workers to become idle -
    ///    this is skipped if forced shutdown is signalled.
    /// 4. Cancel all components and workers using via cancellation token
    ///    and clear global tracker.
    #[tracing::instrument(name = "shutdown", skip_all, fields(num_threads))]
    pub async fn shutdown(self, mut force_shutdown: Receiver<bool>) {
        tracing::Span::current().record("num_threads", self.get_num_threads());
        tracing::warn!("Shutting down idle workers...");

        self.cancellation_tokens
            .cancel(POLLER_ID)
            .expect("Failed to shut down poller gracefully");
        self.cancellation_tokens
            .cancel(CONFIG_READER_ID)
            .expect("Failed to shut down config reader gracefully");
        let tokens_thread = self.cancellation_tokens.clone();
        let tracker_thread = self.tracker.clone();
        // Remove idle threads from tracker and cancel
        let handle = tokio::task::spawn(async move {
            loop {
                tracker_thread
                    .write()
                    .unwrap()
                    .extract_if(|_, state| matches!(state, State::Idle))
                    .for_each(|(id, _)| tokens_thread.cancel(id.0).unwrap());

                if tracker_thread.read().unwrap().is_empty() {
                    break;
                }
            }
        });

        tokio::select! {
            _ = force_shutdown.recv() => {
                tracing::error!("caught second interrupt, shutting down Lorry forcefully.");
            },
            _ = handle => {},
        }
        tracing::warn!("shutting down scheduler threads");
        // Cancel all running threads and clear tracker
        self.cancellation_tokens.cancel_all();
        self.tracker.write().unwrap().clear();

        futures::future::join_all(self.handles).await;
    }
}

/// Receive SIGINT and SIGTERM, sending a bool to the shutdown function
/// on interrupt.
pub async fn signal_handler(tx: Sender<bool>) {
    let mut interrupt_future =
        signal(SignalKind::interrupt()).expect("Failed to setup interrupt signal");
    let mut terminate_future =
        signal(SignalKind::terminate()).expect("Failed to setup terminate signal");

    loop {
        // Note: When testing multiple SIGINT, ensure that Lorry is not
        // running as a background process e.g. through cargo watch
        tokio::select! {
            _ = interrupt_future.recv() => { tracing::debug!("Caught SIGINT")  },
            _ = terminate_future.recv() => { tracing::debug!("Caught SIGTERM") },
        }
        tx.send(true).await.unwrap();
    }
}

/// Gracefully shutdown the axum server when a signal is received
pub async fn graceful_shutdown(shutdown_func: Option<ShutdownHandle>) {
    let (tx, mut rx) = mpsc::channel::<bool>(1);

    // Handle signals
    let signal_handle = tokio::task::spawn(async move {
        signal_handler(tx).await;
    });

    rx.recv().await;
    tracing::info!("caught interrupt, shutting down lorry, peacefully.");
    if let Some(shutdown_func) = shutdown_func {
        shutdown_func.shutdown(rx).await;
    }

    signal_handle.abort();
    tracing::info!("Successfully shut down Lorry");
}
