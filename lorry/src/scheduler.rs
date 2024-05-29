use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use sqlx::Error as SqlxError;
use thiserror::Error;
use tokio::sync::mpsc::error::SendTimeoutError;
use tokio::sync::mpsc::{channel, Receiver};
use tokio::task::spawn;
use tokio::time::{sleep, sleep_until, Instant};
use work_queue::Queue;

use crate::comms::Job;
use crate::give_job::{issue_job, JobGivingError};
use crate::read_config::{read_config, ReadConfigError};
use crate::runner::DefaultRunner;
use crate::url_builder::UrlBuilder;
use crate::web::ControllerSettings;
use crate::worker::{JobAccepted, JobReady, JobResult, State, ThreadId, Worker};
use crate::StateDatabase;
use workerlib::Arguments;

/// Maximum amount of time
pub const CHANNEL_TIMEOUT_MS: u64 = 900;

/// Globally readable object that records the status of each running thread for
/// display in the Lorry web UI.
pub type Tracker = Arc<RwLock<HashMap<ThreadId, State>>>;

#[derive(Error, Debug)]
pub enum SchedulerError {
    #[error("database error: {0}")]
    Database(#[from] SqlxError),
    #[error("error issuing job: {0}")]
    Internal(#[from] JobGivingError),
    #[error("configuration error: {0}")]
    Config(#[from] ReadConfigError),
    #[error("channel timeout: {0}")]
    Timeout(#[from] Box<SendTimeoutError<Job>>),
}

/// JobPoller continuously polls the database looking for new jobs to schedule.
/// When the poller finds a job to pushes it onto the end of the queue where it
/// can be picked up by worker threads.
struct Scheduler {
    pub db: Arc<StateDatabase>,
    pub settings: ControllerSettings,
    pub queue: Queue<JobReady>,
    pub tracker: Tracker,
}

impl Scheduler {
    async fn poll_jobs(self) -> Result<(), SchedulerError> {
        loop {
            if let Some(lorry) = self.db.next().await.map_err(SchedulerError::Database)? {
                let lorry_path = lorry.path.clone();
                if lorry.priority {
                    // toggle off priority if it was set to prevent the job
                    // from running immediately after it was issued.
                    self.db
                        .toggle_priority_run(&lorry_path, false)
                        .await
                        .map_err(SchedulerError::Database)?;
                }
                let (tx, mut rx) = channel::<JobAccepted>(1);
                self.queue.push(JobReady(lorry.clone(), tx));
                let result = rx.recv().await.unwrap();
                let now = crate::comms::TimeStamp::new(chrono::Utc::now().timestamp());
                self.db
                    .set_last_attempted_time(&lorry_path, now)
                    .await
                    .map_err(SchedulerError::Database)?;
                let job = issue_job(&self.db, lorry, &self.settings)
                    .await
                    .map_err(SchedulerError::Internal)?;
                let job_id = job.id;
                result
                    .2
                    .send_timeout(job, Duration::from_millis(CHANNEL_TIMEOUT_MS))
                    .await
                    .map_err(Box::new)?;
                // record that the thread is now busy
                self.tracker
                    .write()
                    .unwrap()
                    .insert(result.0, State::Busy((lorry_path.to_string(), job_id)));
            } else {
                sleep(Duration::from_millis(900)).await;
            }
        }
    }
}

struct ResultPoller {
    pub db: Arc<StateDatabase>,
    pub results_ch: Receiver<JobResult>,
    pub tracker: Tracker,
}

impl ResultPoller {
    async fn update_job(&mut self, op: JobResult) -> Result<(), SchedulerError> {
        // TODO: fixup this API now that the design has changed
        // TODO: These should happen in a transaction
        let mut exit_code: i64 = 0;
        let mut output: Option<String> = None;
        if let Some(err) = op.2 {
            output = Some(err.to_string());
            self.db
                .append_to_job_output(op.1.id, &err.to_string())
                .await?;
            exit_code = -1;
        }
        let now = crate::comms::TimeStamp::new(chrono::Utc::now().timestamp());
        self.db.set_job_updated(op.1.id, now).await?;
        self.db.set_running_job(&op.1.path, None).await?;
        let results = crate::comms::JobFinishedResults {
            exit_code,
            // FIXME: There isn't any reason to record disk usage on a per-job
            // basis so I'm manually setting this to zero for now.
            disk_usage: crate::comms::DiskUsage::new(0),
        };
        self.db.set_job_exit(op.1.id, results, now).await?;
        self.db
            .set_lorry_last_run_status(
                &op.1.path,
                &results,
                &output.unwrap_or("".to_string()),
                crate::comms::DiskUsage::new(0),
                now,
            )
            .await?;
        Ok(())
    }

    async fn poll_results(&mut self) -> Result<(), SchedulerError> {
        loop {
            let result = self.results_ch.recv().await.unwrap();
            let thread_id = result.0;
            self.update_job(result).await?;
            self.tracker.write().unwrap().insert(thread_id, State::Idle);
        }
    }
}

/// ConfigPoller waits for new configuration to be loaded from the remote source
/// and then populates the database accordingly.
struct ConfigPoller((Arc<StateDatabase>, ControllerSettings));

impl ConfigPoller {
    async fn poll_config(self) -> Result<(), ReadConfigError> {
        loop {
            // TODO: When not using a remote git repository for configuration inotify
            // style file watching should be used instead of polling.
            let start = Instant::now();
            read_config(self.0 .0.as_ref(), &self.0 .1).await?;
            sleep_until(start + self.0 .1.confgit_update_period).await;
        }
    }
}

/// Launch a job scheduler thread and return a tracker to view the status of
/// each thread in a the Lorry web ui. Any database errors that happen here are
/// fatal.
pub async fn schedule_all(
    db: Arc<StateDatabase>,
    app_settings: &ControllerSettings,
    worker_settings: &Arguments,
    url_builder: &UrlBuilder,
) -> Result<Tracker, SchedulerError> {
    // initialize the configuration at start, if the configuration is not
    // available it will crash the server immediately. Subsequent updates are
    // handled by the ConfigPoller.
    read_config(&db, app_settings).await?;

    // purge all jobs recorded as running since the scheduler is only now
    // initializing and no jobs can be running.
    let running_jobs = db.get_running_jobs().await?;

    for job_id in running_jobs {
        tracing::info!("cleaning up old job: {}", job_id);
        if let Some(job) = db.get_job_by_id(job_id.0).await? {
            let _ = db
                .set_job_exit(
                    job_id,
                    crate::comms::JobFinishedResults {
                        exit_code: -1,
                        disk_usage: crate::comms::DiskUsage::new(0),
                    },
                    crate::comms::TimeStamp::new(0),
                )
                .await?;
            db.set_running_job(&crate::comms::LorryPath::new(job.path), None)
                .await?;
        } else {
            continue;
        };
    }

    // work stealing queue passed to each thread bound worker
    let queue = Queue::<JobReady>::new(app_settings.n_threads, 4);

    let (result_tx, result_rx) = channel::<JobResult>(32);

    for (i, local_queue) in queue.local_queues().enumerate() {
        let worker = Worker {
            thread_id: ThreadId(i),
            runner: &DefaultRunner {},
            mirror_settings: worker_settings.clone(),
            url_builder: url_builder.clone(),
            polling_interval: Duration::from_millis(850),
            result_ch: result_tx.clone(),
        };
        tracing::info!("spawning new worker thread [{}]", i);
        spawn(async move { worker.work(local_queue).await });
    }

    let tracker = Tracker::new(RwLock::new(HashMap::from_iter(
        (0..app_settings.n_threads).map(|n| (ThreadId(n), State::Idle)),
    )));

    let scheduler_db = db.clone();
    let scheduler_config = app_settings.clone();
    let scheduler_tracker = Arc::clone(&tracker);
    spawn(async move {
        let scheduler = Scheduler {
            db: scheduler_db,
            settings: scheduler_config,
            queue,
            tracker: scheduler_tracker,
        };
        scheduler.poll_jobs().await.expect("job poller shutdown");
    });

    let results_poller_db = db.clone();
    let results_tracker = Arc::clone(&tracker);
    spawn(async move {
        let mut result_poller = ResultPoller {
            db: results_poller_db,
            results_ch: result_rx,
            tracker: results_tracker,
        };
        result_poller
            .poll_results()
            .await
            .expect("result poller shutdown");
    });

    let config_poller_db = db.clone();
    let config_poller_config = app_settings.clone();
    spawn(async move {
        ConfigPoller((config_poller_db, config_poller_config))
            .poll_config()
            .await
            .expect("config poller shutdown");
    });

    Ok(tracker)
}
