use crate::comms::{Job, JobId};
use crate::executor::{Executor, Params as ExecutorParams};
use crate::scheduler::CHANNEL_TIMEOUT_MS;
use crate::state_db::LorryEntry;
use crate::url_builder::UrlBuilder;
use std::error::Error as StdError;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{channel, Sender};
use tokio::sync::Mutex;
use tokio::task::spawn;
use tokio::time::{sleep, Instant};
use tokio_util::sync::CancellationToken;
use work_queue::LocalQueue;
use workerlib::{Error, MirrorStatus};

/// State of a given thread, can only be busy or idle.
#[derive(Clone, Debug)]
pub enum State {
    /// JobId the thread is currently processing
    Busy((String, JobId)),

    Idle,
}

/// A simple numeric identifier for tracking active threads.
#[derive(Clone, Debug, Hash, Copy, Eq, PartialEq, Default)]
pub struct ThreadId(pub usize);

/// Work stealing local job queue
pub type LocalJobQueue = LocalQueue<JobReady>;

pub struct JobReady(pub LorryEntry, pub Sender<JobAccepted>);

#[allow(dead_code)]
/// Indicates that a [JobReady] has been stolen off [LocalJobQueue] by a worker.
/// The scheduler receives the [Sender<Job>] so that a JobAccepted
/// (containing a lorry) can be exchanged for a [Job]
/// (a running instance of the [LorryEntry])
/// Contains a [CancellationToken](tokio_util::sync::CancellationToken) to
/// cancel a job prematurely if requested
pub struct JobAccepted(
    pub ThreadId,
    pub LorryEntry,
    pub Sender<Job>,
    pub CancellationToken,
);

/// A message to indicate the status of a particular job as returned from a
/// worker thread.
pub struct JobResult(pub ThreadId, pub Job, pub Result<MirrorStatus, Error>);

/// Runner is responsible for executing mirroring operations from within a
/// worker thread.
#[async_trait::async_trait]
pub trait Worker: Send + Sync {
    /// Run the Lorry job returning any failure that happened during the
    /// mirroring operation.
    async fn work(self, queue: LocalJobQueue) -> Result<(), Box<dyn StdError>>;
}

/// Worker is a thread bound to a channel that is responsible for running
/// Lorry operations. All operations have a timeout and when that timeout is
/// exceeded the underlying operations are killed. When all threads are busy
/// jobs are added to queue and scheduled when a thread becomes available.
/// Workers only communicate by passing messages and have no access to the
/// underlying data store.
pub struct DefaultWorker<E>
where
    E: Executor + Clone + Send + Sync + 'static,
{
    /// Unique thread ID
    pub thread_id: ThreadId,

    /// Static runner implementation, typically just DefaultRunner
    pub runner: Arc<Mutex<Box<E>>>,

    /// Settings passed into workerlib
    pub mirror_settings: workerlib::Arguments,

    /// Used to construct URLs that pass into workerlib
    pub url_builder: UrlBuilder,

    /// Interval used to poll for jobs from the queue within the worker thread
    pub polling_interval: Duration,

    /// Channel to send results from the worker back to the scheduler
    pub result_ch: Sender<JobResult>,
}

#[async_trait::async_trait]
impl<E> Worker for DefaultWorker<E>
where
    E: Executor + Clone + Send + Sync + 'static,
{
    /// A message (ready job) is taken from the queue and a job channel is established
    /// The message contains a Sender for JobAccepted which indicates the job is taken
    /// Job accepted contains lorryEntry but not a job
    ///
    /// worker sends job channel sender and cancellation channel sender.
    /// Through the Sender<JobAccepted> back to poller
    ///
    /// Poller maps lorryEntry to job
    ///
    async fn work(self, mut queue: LocalJobQueue) -> Result<(), Box<dyn StdError>> {
        loop {
            if let Some(message) = queue.pop() {
                // Global timeout where if it is exceeded we will kill the
                // underlying job.
                //
                // TODO: individual mirrors should be able to specify this too.
                let timeout = message.0.lorry_timeout;
                let now = Instant::now();
                // Channel to send Job (running instance of LorryEntry)
                let (tx, mut rx) = channel::<Job>(1);
                // Job specific cancellation token
                let cancellation_token = CancellationToken::new();
                // Send JobAccepted to scheduler to request a Job
                message
                    .1
                    .send_timeout(
                        JobAccepted(
                            self.thread_id,
                            message.0.clone(),
                            tx,
                            cancellation_token.clone(),
                        ),
                        Duration::from_millis(CHANNEL_TIMEOUT_MS),
                    )
                    .await
                    .unwrap();

                let job = rx.recv().await.unwrap();
                let thread_id = self.thread_id;
                let working_area = self.mirror_settings.working_area.clone();
                let target_url = self
                    .url_builder
                    .build(&job.mirror_server_base_url, job.insecure);

                let mirror_settings = self.mirror_settings.clone();
                let worker_job = job.clone();
                let result_ch = self.result_ch.clone();
                let runner = self.runner.clone();

                let mirror_path = worker_job.path.to_string();

                // Handle Job currently running on worker
                let handle = spawn(async move {
                    let runner = runner.lock().await;
                    match runner
                        .run(&ExecutorParams {
                            working_area: working_area.as_path(),
                            job: &worker_job,
                            target_url: &target_url,
                            mirror_settings: &mirror_settings,
                        })
                        .await
                    {
                        Ok(status) => {
                            tracing::info!("mirroring operation for {:?}, completed", mirror_path);
                            result_ch
                                .send_timeout(
                                    JobResult(thread_id, worker_job, Ok(status)),
                                    Duration::from_secs(CHANNEL_TIMEOUT_MS),
                                )
                                .await
                                .unwrap();
                        }
                        Err(err) => {
                            match err {
                                Error::SomeRefspecsFailed { refs: _, n_failed } => {
                                    tracing::info!(
                                        "Mirroring operation for {:?} as {} failed refs",
                                        mirror_path,
                                        n_failed
                                    );
                                }
                                _ => {
                                    tracing::info!(
                                        "Mirroring operation for {:?} has failed: {:?}",
                                        mirror_path,
                                        err
                                    );
                                }
                            }

                            result_ch
                                .send_timeout(
                                    JobResult(thread_id, worker_job, Err(err)),
                                    Duration::from_secs(CHANNEL_TIMEOUT_MS),
                                )
                                .await
                                .unwrap();
                        }
                    };
                });
                // awaits worker job and checks cancelled and timeout conditions.
                // If a condition is met, the handle is aborted - Worker drops job and is freed
                // A failed result is sent to the Recorder to record to the DB.
                'handle_loop: while !handle.is_finished() {
                    // If the user has requested to cancel the current job
                    if cancellation_token.is_cancelled() {
                        tracing::warn!("Job has been cancelled [{:?}], terminating", job.id);
                        handle.abort();
                        self.result_ch
                            .send_timeout(
                                JobResult(thread_id, job, Err(workerlib::Error::JobCancelled)),
                                Duration::from_secs(CHANNEL_TIMEOUT_MS),
                            )
                            .await
                            .unwrap();
                        break 'handle_loop;
                    }
                    // If the job has exceeded its timeout defined in the config file
                    if now.elapsed() >= timeout {
                        tracing::warn!(
                            "job has exceeded its allocated runtime [{:?}], terminating",
                            timeout
                        );
                        handle.abort();
                        self.result_ch
                            .send_timeout(
                                JobResult(
                                    thread_id,
                                    job,
                                    Err(Error::TimeoutExceeded {
                                        seconds: now.elapsed().as_secs(),
                                    }),
                                ),
                                Duration::from_secs(CHANNEL_TIMEOUT_MS),
                            )
                            .await
                            .unwrap();
                        break 'handle_loop;
                    };
                    // Log if job has exceeded runtime of 60 seconds but do not cancel worker
                    let elapsed = now.elapsed();
                    let elapsed_seconds = elapsed.as_secs();
                    if (elapsed_seconds as f32 / 60.0) % 1.0 == 0.0 && elapsed_seconds > 0 {
                        tracing::info!(
                            "Thread {:?} [{}] has been active for {:?}",
                            self.thread_id,
                            message.0.path.to_string(),
                            elapsed,
                        );
                    }
                    sleep(self.polling_interval).await;
                }
            } else {
                sleep(self.polling_interval).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comms::{JobExitStatus, LorryPath, TimeStamp};
    use async_trait::async_trait;
    use tokio::sync::mpsc::channel;
    use url::Url;
    use work_queue::Queue;
    use workerlib::{lorry_specs::SingleLorry, LorrySpec};

    #[derive(Clone)]
    struct NoopRunner;

    #[async_trait]
    impl Executor for NoopRunner {
        async fn run(&self, _params: &ExecutorParams) -> Result<MirrorStatus, Error> {
            Ok(MirrorStatus::default())
        }
    }

    #[tokio::test]
    async fn test_worker_single_op() {
        let queue = Queue::<JobReady>::new(1, 1);

        let (tx, mut rx) = channel::<JobAccepted>(1);
        let (result_tx, mut result_rx) = channel::<JobResult>(32);

        let worker = DefaultWorker {
            thread_id: ThreadId(0),
            runner: Arc::new(Mutex::new(Box::new(NoopRunner {}))),
            polling_interval: Duration::from_millis(300),
            url_builder: UrlBuilder::default(),
            mirror_settings: workerlib::Arguments::default(),
            result_ch: result_tx,
        };

        let local_job_queue = queue.local_queues().next().unwrap();

        spawn(async move {
            worker.work(local_job_queue).await.unwrap();
        });

        // TODO: implement defaults
        queue.push(JobReady(
            LorryEntry {
                path: LorryPath::new(String::new()),
                name: String::new(),
                spec: LorrySpec::Git(SingleLorry::default()),
                running_job: None,
                last_run: TimeStamp(0),
                last_attempted: TimeStamp(0),
                interval: Duration::from_secs(0),
                lorry_timeout: Duration::from_secs(10),
                last_run_results: JobExitStatus::FinishedExitCode(-1),
                last_run_error: None,
                purge_from_before: TimeStamp(0),
                priority: false,
            },
            tx,
        ));

        let accepted = rx.recv().await.unwrap();
        assert!(accepted.0 .0 == 0);
        let start_ch = accepted.2;
        start_ch
            .send(Job {
                lorry_name: String::from("test lorry"),
                lorry_spec: LorrySpec::Git(SingleLorry::default()),
                id: JobId(0),
                path: LorryPath::new(String::new()),
                purge_cutoff: TimeStamp(0),
                insecure: None,
                mirror_server_base_url: Url::parse("http://localhost:8080").unwrap(),
                cancelled: false,
            })
            .await
            .unwrap();

        let result = result_rx.recv().await.unwrap();
        assert!(result.0 .0 == 0);
        assert!(result.1.lorry_name == "test lorry");
        assert!(result.2.is_ok());
    }
}
