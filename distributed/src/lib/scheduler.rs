use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use sqlx::Error as SqlxError;
use thiserror::Error;
use tokio::sync::mpsc::{channel, Sender};
use tokio::task::spawn;
use tokio::time::{sleep, sleep_until, Instant};
use work_queue::{LocalQueue, Queue};
use workerlib::{self, MirroringError};

use crate::comms::{Job, JobRequest, TimeStamp};
use crate::give_job::{get_job, JobGivingError};
use crate::minion::WorkerArguments;
use crate::read_config::{read_config, ReadConfigError};
use crate::state_db::LorryEntry;
use crate::ControllerSettings;
use crate::StateDatabase;

#[derive(Error, Debug)]
pub enum SchedulerError {
    #[error("database error")]
    Database(#[from] SqlxError),
}

/// Run the mirroring job in the local thread.
async fn run_job(job: Job, args: WorkerArguments) -> Result<(), workerlib::MirroringError> {
    {
        //Test if we need to remove the internal repos because the controller believes they are corrupt
        let lorry_working_area = args
            .mirroring_settings
            .working_area
            .join(job.lorry_name.replace('/', "_"));
        for repo in ["git-a", "git-b"] {
            //TODO should this functionality be placed into the worker library instead perhaps?
            let repo_path = lorry_working_area.join(repo);

            if !repo_path.exists() {
                break;
            }
            let fetch_head = repo_path.join("FETCH_HEAD");
            let delete_this_internal = fetch_head
                .metadata()
                .and_then(|m| m.modified())
                .map(|system_time| {
                    TimeStamp::new(chrono::DateTime::<chrono::Utc>::from(system_time).timestamp())
                })
                .map(|last_modified| last_modified < job.purge_cutoff)
                .unwrap_or(false); //err on the side of not doing anything

            if delete_this_internal {
                std::fs::remove_dir_all(repo_path).expect("failed to delete internal repo")
            }
        }
    };

    let mirror_server_base_url = args.base_url(&job);

    workerlib::mirror(
        &job.lorry_name,
        &job.lorry_spec,
        &mirror_server_base_url,
        &args.mirroring_settings,
    )
    .await
}

/// State of a given thread, can only be busy or idle.
#[derive(Clone, Debug, Copy)]
pub enum State {
    Busy,
    Idle,
}

/// A simple numeric identifier for tracking active threads
#[derive(Clone, Debug, Hash, Copy, Eq, PartialEq, Default)]
pub struct ThreadId(pub usize);

/// Globally readable object that records the status of each running thread for
/// display in the Lorry web UI.
pub type Tracker = Arc<RwLock<HashMap<ThreadId, State>>>;

/// A message to indicate the status of a particular job as returned from a
/// worker thread
#[derive(Debug)]
struct Operation(ThreadId, Job, Option<MirroringError>);

/// Worker is a thread bound to a channel that is responsible for running
/// Lorry operations. All operations have a timeout and when that timeout is
/// exceeded the underlying operations are killed. When all threads are busy
/// jobs are added to queue and scheduled when a thread becomes available.
/// Workers only communicate by passing messages and have no access to the
/// underlying data store.
struct Worker(
    (
        ThreadId,
        LocalQueue<(LorryEntry, Job)>,
        Sender<Operation>,
        Sender<ThreadId>,
        WorkerArguments,
    ),
);

impl Worker {
    async fn listen(mut self) {
        loop {
            if let Some(job) = self.0 .1.pop() {
                // global timeout where if it is exceeded we will kill the
                // underlying job.
                // TODO: individual mirrors should be able to specify this too.
                let timeout = Duration::from_secs(job.0.lorry_timeout.0 as u64);
                let now = Instant::now();

                let job_2 = job.clone();

                let (thread_id, job_ch, job_ch_2, init_ch, args) = (
                    self.0 .0,
                    self.0 .2.clone(),
                    self.0 .2.clone(),
                    self.0 .3.clone(),
                    self.0 .4.clone(),
                );
                let handle = spawn(async move {
                    init_ch.send(thread_id).await.unwrap();
                    if let Err(err) = run_job(job.1.clone(), args).await {
                        tracing::error!("mirroring operation has failed: {:?}", err);
                        // result_ch.send((self.0.0, job, Some(err))).await.unwrap()
                        job_ch
                            .send(Operation(thread_id, job.1.clone(), Some(err)))
                            .await
                            .unwrap();
                    } else {
                        tracing::info!("mirroring operation completed");
                        job_ch
                            .send(Operation(thread_id, job.1.clone(), None))
                            .await
                            .unwrap();
                        // result_ch.send((job, None)).await.unwrap();
                    };
                });
                while !handle.is_finished() {
                    if now.elapsed() >= timeout {
                        tracing::warn!(
                            "job has exceeded it's allocated runtime [{:?}], terminating",
                            timeout
                        );
                        handle.abort();
                        job_ch_2
                            .send(Operation(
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
                    println!("worker is busy...");
                    sleep(Duration::from_millis(800)).await;
                }
            } else {
                sleep(Duration::from_millis(900)).await;
            }
        }
    }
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

async fn update_job(op: Operation, db: Arc<StateDatabase>) -> Result<(), SchedulerError> {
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

pub async fn schedule_all_2(
    db: Arc<StateDatabase>,
    app_settings: &ControllerSettings,
) -> Result<Tracker, SchedulerError> {
    let worker_args = WorkerArguments::base();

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
    let (job_tx, mut job_rx) = channel::<Operation>(32);
    // channel to notify the scheduler when new jobs are starting
    let (init_tx, mut init_rx) = channel::<ThreadId>(32);
    for (i, local_queue) in queue.local_queues().enumerate() {
        let worker = Worker((
            ThreadId(i),
            local_queue,
            job_tx.clone(),
            init_tx.clone(),
            worker_args.clone(),
        ));
        tracing::info!("spawning new worker thread [{}]", i);
        spawn(async move { worker.listen().await });
    }

    drop(job_tx);
    drop(init_tx);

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
                job_res = job_rx.recv() => {
                    let job_res = job_res.unwrap();
                    let thread_id = job_res.0;
                    update_job(job_res, db.clone()).await.unwrap();
                    let mut tracker = tracker_2.write().unwrap();
                    tracker.insert(thread_id, State::Idle);
                }
                thread_id = init_rx.recv() => {
                    let thread_id = thread_id.unwrap();
                    let mut tracker = tracker_2.write().unwrap();
                    tracker.insert(thread_id, State::Busy);

                }
            };
        }
    });

    Ok(tracker_3)
}
