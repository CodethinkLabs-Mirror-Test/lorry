use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use sqlx::Error as SqlxError;
use thiserror::Error;
use tokio::sync::mpsc::channel;
use tokio::task::spawn;
use tokio::time::{sleep, sleep_until, Instant};
use work_queue::Queue;

use crate::comms::{Job, JobRequest};
use crate::give_job::{get_job, JobGivingError};
use crate::read_config::{read_config, ReadConfigError};
use crate::runner::DefaultRunner;
use crate::state_db::LorryEntry;
use crate::url_builder::UrlBuilder;
use crate::web::ControllerSettings;
use crate::worker::{JobResult, JobStatus, State, ThreadId, Worker, WorkerParams};
use crate::StateDatabase;
use workerlib::Arguments;

/// Globally readable object that records the status of each running thread for
/// display in the Lorry web UI.
pub type Tracker = Arc<RwLock<HashMap<ThreadId, State>>>;

#[derive(Error, Debug)]
pub enum SchedulerError {
    #[error("database error")]
    Database(#[from] SqlxError),
}

/// JobPoller continuously polls the database looking for new jobs to schedule.
/// When the poller finds a job to pushes it onto the end of the queue where it
/// can be picked up by worker threads.
struct JobPoller(
    (
        Arc<StateDatabase>,
        ControllerSettings,
        Queue<(LorryEntry, Job)>,
    ),
);

impl JobPoller {
    async fn poll_jobs(self) -> Result<(), JobGivingError> {
        loop {
            if let Some(job) = get_job(
                self.0 .0.as_ref(),
                &self.0 .1,
                &JobRequest {
                    host: String::from("localhost"),
                    pid: 0,
                },
            )
            .await?
            {
                tracing::debug!("processing new job {:?}", job);
                self.0 .2.push((job.0.clone(), job.1.clone()));
            } else {
                sleep(Duration::from_millis(900)).await;
            };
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

async fn update_job(op: JobResult, db: Arc<StateDatabase>) -> Result<(), SchedulerError> {
    // TODO: fixup this API now that the design has changed
    // TODO: These should happen in a transaction
    let mut exit_code: i64 = 0;
    let mut output: Option<String> = None;
    if let Some(err) = op.2 {
        output = Some(err.to_string());
        db.append_to_job_output(op.1.id, &err.to_string()).await?;
        exit_code = -1;
    }
    let now = db.get_current_time().await;
    db.set_job_updated(op.1.id, now).await?;
    db.set_running_job(&op.1.path, None).await?;
    let results = crate::comms::JobFinishedResults {
        exit_code,
        // FIXME: There isn't any reason to record disk usage on a per-job
        // basis so I'm manually setting this to zero for now.
        disk_usage: crate::comms::DiskUsage::new(0),
    };
    db.set_job_exit(op.1.id, results, now).await?;
    db.set_lorry_last_run_status(
        &op.1.path,
        &results,
        &output.unwrap_or("".to_string()),
        crate::comms::DiskUsage::new(0),
        now,
    )
    .await?;
    Ok(())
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
    let queue = Queue::<(LorryEntry, Job)>::new(app_settings.n_threads, 4);
    // channel to handle job results on
    let (result_tx, mut result_rx) = channel::<JobResult>(32);
    // channel to notify the scheduler when new jobs are starting
    let (status_tx, mut status_rx) = channel::<JobStatus>(32);
    for (i, local_queue) in queue.local_queues().enumerate() {
        let worker = Worker {
            thread_id: ThreadId(i),
            runner: &DefaultRunner {},
            mirror_settings: worker_settings.clone(),
            url_builder: url_builder.clone(),
            polling_interval: Duration::from_millis(850),
        };
        let params = WorkerParams {
            status_ch: status_tx.clone(),
            result_ch: result_tx.clone(),
            job_queue: local_queue,
        };
        tracing::info!("spawning new worker thread [{}]", i);
        spawn(async move { worker.work(params).await });
    }

    let job_poller_db = db.clone();
    let job_poller_config = app_settings.clone();
    spawn(async move {
        JobPoller((job_poller_db, job_poller_config, queue))
            .poll_jobs()
            .await
            .expect("job poller shutdown");
    });

    let config_poller_db = db.clone();
    let config_poller_config = app_settings.clone();
    spawn(async move {
        ConfigPoller((config_poller_db, config_poller_config))
            .poll_config()
            .await
            .expect("config poller shutdown");
    });

    let tracker = Tracker::new(RwLock::new(HashMap::from_iter(
        (1..app_settings.n_threads).map(|n| (ThreadId(n), State::Idle)),
    )));

    let tracker_2 = Arc::clone(&tracker);
    let tracker_3 = Arc::clone(&tracker);

    spawn(async move {
        loop {
            tokio::select! {
                job_res = result_rx.recv() => {
                    let job_res = job_res.unwrap();
                    let thread_id = job_res.0;
                    update_job(job_res, db.clone()).await.unwrap();
                    let mut tracker = tracker_2.write().unwrap();
                    tracker.insert(thread_id, State::Idle);
                }
                Some(status) = status_rx.recv() => {
                    let mut tracker = tracker_2.write().unwrap();
                    tracker.insert(status.0, status.1);

                }
            };
        }
    });

    Ok(tracker_3)
}
