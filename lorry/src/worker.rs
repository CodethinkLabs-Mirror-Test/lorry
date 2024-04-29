use std::time::Duration;

use tokio::sync::mpsc::Sender;
use tokio::task::spawn;
use tokio::time::{sleep, Instant};
use work_queue::LocalQueue;

use crate::comms::{Job, JobId};
use crate::runner::{Params as RunnerParams, Runner};
use crate::state_db::LorryEntry;
use crate::url_builder::UrlBuilder;
use workerlib::MirroringError;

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

/// A message to indicate the status of a particular job as returned from a
/// worker thread.
#[derive(Debug)]
pub struct JobResult(pub ThreadId, pub Job, pub Option<MirroringError>);

/// Used to signal that the worker is changing states stopping or starting a
/// new job.
#[derive(Debug)]
pub struct JobStatus(pub ThreadId, pub State);

/// Work stealing local job queue
pub type LocalJobQueue = LocalQueue<(LorryEntry, Job)>;

pub struct WorkerParams {
    pub status_ch: Sender<JobStatus>,
    pub result_ch: Sender<JobResult>,
    pub job_queue: LocalJobQueue,
}

/// Worker is a thread bound to a channel that is responsible for running
/// Lorry operations. All operations have a timeout and when that timeout is
/// exceeded the underlying operations are killed. When all threads are busy
/// jobs are added to queue and scheduled when a thread becomes available.
/// Workers only communicate by passing messages and have no access to the
/// underlying data store.
pub struct Worker {
    /// unique thread id
    pub thread_id: ThreadId,
    /// static runner implementation, typically just DefaultRunner
    pub runner: &'static dyn Runner,
    /// settings passed into workerlib
    pub mirror_settings: workerlib::Arguments,
    /// used to construct URLs that pass into workerlib
    pub url_builder: UrlBuilder,
    /// interval used to poll for jobs from the queue within the worker thread
    pub polling_interval: Duration,
}

impl Worker {
    pub async fn work(self, mut params: WorkerParams) {
        loop {
            if let Some(job) = params.job_queue.pop() {
                // global timeout where if it is exceeded we will kill the
                // underlying job.
                // TODO: individual mirrors should be able to specify this too.
                let timeout = Duration::from_secs(job.0.lorry_timeout.0 as u64);
                let now = Instant::now();

                let job_2 = job.clone();

                let thread_id = self.thread_id;
                let result_ch = params.result_ch.clone();
                let status_ch = params.status_ch.clone();

                let working_area = self.mirror_settings.working_area.clone();
                let target_url = self
                    .url_builder
                    .build(&job.1.mirror_server_base_url, job.1.insecure);
                let mirror_settings = self.mirror_settings.clone();

                let handle = spawn(async move {
                    // toggle the job as started
                    status_ch
                        .send(JobStatus(
                            thread_id,
                            State::Busy((job.1.lorry_name.clone(), job.1.id)),
                        ))
                        .await
                        .unwrap();

                    if let Err(err) = self
                        .runner
                        .run(&RunnerParams {
                            working_area: working_area.as_path(),
                            job: &job.1,
                            target_url: &target_url,
                            mirror_settings: &mirror_settings,
                        })
                        .await
                    {
                        tracing::error!("mirroring operation has failed: {:?}", err);
                        result_ch
                            .send(JobResult(thread_id, job.1.clone(), Some(err)))
                            .await
                            .unwrap();
                    } else {
                        tracing::info!("mirroring operation completed");
                        result_ch
                            .send(JobResult(thread_id, job.1.clone(), None))
                            .await
                            .unwrap();
                    };
                });

                let result_ch = params.result_ch.clone();

                while !handle.is_finished() {
                    if now.elapsed() >= timeout {
                        tracing::warn!(
                            "job has exceeded it's allocated runtime [{:?}], terminating",
                            timeout
                        );
                        handle.abort();
                        result_ch
                            .send(JobResult(
                                thread_id,
                                job_2.1.clone(),
                                Some(MirroringError::TimeoutExceeded {
                                    seconds: now.elapsed().as_secs(),
                                }),
                            ))
                            .await
                            .unwrap();
                        return;
                    };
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

    use async_trait::async_trait;

    use tokio::sync::mpsc::channel;
    use url::Url;
    use work_queue::Queue;
    use workerlib::{lorry_specs::SingleLorry, LorrySpec};

    use crate::comms::{
        DiskUsage, Interval, JobExitStatus, JobFinishedResults, LorryPath, TimeStamp,
    };

    use super::*;

    struct NoopRunner;

    #[async_trait]
    impl Runner for NoopRunner {
        async fn run(&self, _params: &RunnerParams) -> Result<(), MirroringError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn test_worker_single_op() {
        let queue = Queue::<(LorryEntry, Job)>::new(1, 1);
        let (results_tx, mut results_rx) = channel::<JobResult>(1);
        let (status_tx, mut status_rx) = channel::<JobStatus>(1);

        let worker = Worker {
            thread_id: ThreadId(0),
            runner: &NoopRunner {},
            polling_interval: Duration::from_millis(300),
            url_builder: UrlBuilder::default(),
            mirror_settings: workerlib::Arguments::base(),
        };

        let local_job_queue = queue.local_queues().next().unwrap();

        let worker_params = WorkerParams {
            status_ch: status_tx,
            result_ch: results_tx,
            job_queue: local_job_queue,
        };

        spawn(async move {
            worker.work(worker_params).await;
        });

        // TODO: implement defaults
        queue.push((
            LorryEntry {
                path: LorryPath::new(String::new()),
                lorry_name: String::new(),
                lorry_spec: LorrySpec::Git(SingleLorry {
                    url: String::new(),
                    check_ssl_certificates: false,
                    refspecs: None,
                    lfs: None,
                    gc: None,
                }),
                running_job: None,
                last_run: TimeStamp::new(0),
                last_attempted: TimeStamp::new(0),
                interval: Interval(0),
                lorry_timeout: Interval(0),
                last_run_results: JobExitStatus::Finished(JobFinishedResults {
                    exit_code: -1,
                    disk_usage: DiskUsage::new(0),
                }),
                last_run_error: None,
                purge_before: TimeStamp::new(0),
                priority: false,
            },
            Job {
                lorry_name: String::from("test lorry"),
                lorry_spec: LorrySpec::Git(SingleLorry {
                    url: String::new(),
                    check_ssl_certificates: false,
                    refspecs: None,
                    lfs: None,
                    gc: None,
                }),
                id: JobId(0),
                path: LorryPath::new(String::new()),
                purge_cutoff: TimeStamp::new(0),
                insecure: None,
                mirror_server_base_url: Url::parse("http://localhost:8080").unwrap(),
            },
        ));
        let job_res = spawn(async move {
            loop {
                tokio::select! {
                    job_res = results_rx.recv() => {
                        let job_res = job_res.unwrap();
                        return job_res
                    }
                    Some(status) = status_rx.recv() => {
                        assert!(status.0.0 == 0);
                        assert!(matches!(status.1, State::Busy{..}))
                    }
                };
            }
        })
        .await
        .unwrap();
        assert!(job_res.0 .0 == 0);
        assert!(job_res.1.lorry_name == "test lorry");
    }
}
