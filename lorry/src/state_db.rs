use std::ops::Deref;
use std::str::FromStr;

use sqlx::{
    migrate::MigrateDatabase,
    sqlite::{SqliteConnectOptions, SqliteQueryResult},
    Sqlite, SqlitePool,
};

use crate::comms;

// FIXME: these abstractions leak
use crate::web::routes::list_jobs;

/// This is used so we can return sqlx::Error s wrapped nicely as a JSON value in our errors.
fn dump_debug<S>(val: impl std::fmt::Debug, s: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    s.serialize_str(&format!("{:?}", val))
}

/// models suitable for serialization in the UI
pub mod models {

    use std::fmt::Display;
    use std::time::{SystemTime, UNIX_EPOCH};

    pub struct UnixTime(pub i64);

    #[derive(Debug, Clone)]
    /// status of the lorry as seen by the scheduler
    pub enum Status {
        /// The Lorry is actively working
        Running,
        /// The Lorry is ready to start
        Ready,
        /// The Lorry is idle and waiting
        Idle,
    }

    impl Status {
        /// create a new status object, NOTE: this is a copy of ready_to_run
        /// in give_job.rs and may reflect a slightly different reality since
        /// that function call will be ran at a later time
        pub fn new(running: bool, last_run: UnixTime, interval: UnixTime) -> Self {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            let ready = (now.as_secs() as i64 - last_run.0) >= interval.0;
            if running {
                Status::Running
            } else if ready {
                Status::Ready
            } else {
                Status::Idle
            }
        }
    }

    impl Display for Status {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Status::Running => f.write_str("Running"),
                Status::Ready => f.write_str("Ready"),
                Status::Idle => f.write_str("Idle"),
            }
        }
    }

    #[derive(Debug, Clone)]
    pub struct Job {
        pub id: i64,
        pub path: String,
        pub started: i64,
        pub ended: Option<i64>,
        pub exit_code: Option<i64>,
        pub output: Option<String>,
    }

    #[derive(Debug, Clone)]
    pub struct Lorry {
        pub path: String,
        pub interval: i64,
        pub timeout: i64,
        pub status: Status,
        pub last_run: i64,
        pub last_successful_run: Option<i64>,
        pub last_exit_code: Option<i64>,
    }
}

/// initialize the database and run migrations
pub async fn init_and_migrate(db_url: &str) -> Result<(), sqlx::Error> {
    let connect_opts = SqliteConnectOptions::from_str(db_url)?;
    if !Sqlite::database_exists(db_url).await? {
        Sqlite::create_database(db_url).await?;
    }
    let me = SqlitePool::connect_with(connect_opts)
        .await
        .map_err(|e| {
            tracing::error!("DB setup failed:{}", e);
            e
        })
        .map(StateDatabase)?;
    sqlx::migrate!().run(&me.0).await.map_err(|e| {
        tracing::error!("DB migrations failed:{}", e);
        e
    })?;
    me.close().await;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct StateDatabase(SqlitePool);

impl AsRef<SqlitePool> for StateDatabase {
    fn as_ref(&self) -> &SqlitePool {
        &self.0
    }
}

impl Deref for StateDatabase {
    type Target = SqlitePool;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

//TODO tear this one up into "queries" and "updates" submodules? Or some other organisation, anything over this single clump of code
impl StateDatabase {
    #[tracing::instrument(skip_all)]
    pub async fn connect(db_url: &str, read_only: bool) -> Result<StateDatabase, sqlx::Error> {
        let mut connect_opts = SqliteConnectOptions::from_str(db_url)?;
        if read_only {
            connect_opts = connect_opts.read_only(true);
        }
        let pool = SqlitePool::connect_with(connect_opts).await?;
        Ok(StateDatabase(pool))
    }

    #[tracing::instrument(skip_all)]
    pub async fn get_all_lorries_info(&self) -> Result<Vec<LorryEntry>, sqlx::Error> {
        sqlx::query!("SELECT * FROM lorries ORDER BY (max(last_run, last_attempted) + interval)")
            //TODO this code is repeated with find_lorry_running_job; maybe they can be squashed together?
            .map(|l| {
                let (name, spec): (String, workerlib::LorrySpec) =
                    workerlib::extract_lorry_specs(l.text)
                        .unwrap()
                        .into_iter()
                        .next()
                        .unwrap(); // Lorry entry should only ever hold ONE lorry spec
                LorriesRow {
                    path: comms::LorryPath::new(l.path),
                    name,
                    spec,
                    running_job: l.running_job,
                    last_run: comms::TimeStamp::new(l.last_run),
                    last_attempted: comms::TimeStamp::new(l.last_attempted),
                    interval: comms::Interval::new(l.interval),
                    lorry_timeout: comms::Interval::new(l.lorry_timeout),
                    disk_usage: l.disk_usage.map(comms::DiskUsage::new),
                    last_run_exit: l.last_run_exit,
                    last_run_error: l.last_run_error,
                    purge_from_before: comms::TimeStamp::new(l.purge_from_before), //TODO: we could use DATETIME in the DB and read this as https://docs.rs/sqlx/latest/sqlx/types/chrono/struct.DateTime.html maybe?
                    priority: l.priority,
                }
                .into()
            })
            .fetch_all(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub async fn get_all_lorries_info_simple(&self) -> Result<Vec<models::Lorry>, sqlx::Error> {
        sqlx::query!(
            r#"
SELECT * FROM lorries 
ORDER BY 
    CASE
        -- show running jobs first
        WHEN running_job IS NOT NULL THEN 10
        ELSE 0
    END DESC,
    -- then order by last run
    max(last_run, last_attempted)
"#
        )
        .map(|l| models::Lorry {
            path: l.path,
            interval: l.interval,
            timeout: l.lorry_timeout,
            last_run: l.last_run,
            status: models::Status::new(
                l.running_job.is_some_and(|running| running > 0),
                models::UnixTime(std::cmp::max(l.last_run, l.last_attempted)),
                models::UnixTime(l.interval),
            ),
            last_successful_run: l.last_successful_run,
            last_exit_code: l.last_run_exit,
        })
        .fetch_all(&self.0)
        .await
        .map_err(|e| {
            tracing::error!("DB operation failed:{}", e);
            e
        })
    }

    #[tracing::instrument(skip_all)]
    pub async fn get_amount_of_lorries(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM lorries")
            .fetch_one(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
            .map(|r| r.count)
    }

    #[tracing::instrument(skip_all)]
    pub async fn get_amount_of_failing_lorries(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM lorries WHERE last_run_exit != 0")
            .fetch_one(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
            .map(|r| r.count)
    }

    #[tracing::instrument(skip_all)]
    pub async fn get_amount_of_successful_lorries(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM lorries WHERE last_run_exit == 0")
            .fetch_one(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
            .map(|r| r.count)
    }

    #[tracing::instrument(skip_all)]
    /// return any available job for running or None if there is nothing to do
    pub(crate) async fn next(&self) -> Result<Option<LorryEntry>, sqlx::Error> {
        let row = sqlx::query!(
            r#"
SELECT * FROM lorries 
WHERE 
    (priority = 1 AND running_job IS NULL)
    OR (strftime('%s', 'now') - (MAX(last_run, last_attempted)) > interval AND running_job IS NULL)
ORDER BY
    CASE
        -- priority runs happen asap
        WHEN priority = 1 THEN 10
        -- followed by jobs which have never been ran
        WHEN last_run IS NULL THEN 5
        ELSE 0
    END DESC,
    -- finally jobs that are ready are ran based on order of previous runs
    last_run ASC
LIMIT 1
"#
        )
        .fetch_optional(&self.0)
        .await?;
        if let Some(l) = row {
            let (name, spec): (String, workerlib::LorrySpec) =
                workerlib::extract_lorry_specs(l.text)
                    .unwrap()
                    .into_iter()
                    .next()
                    .unwrap(); // Lorry entry should only ever hold ONE lorry spec
            let ret = LorriesRow {
                path: comms::LorryPath::new(l.path),
                name,
                spec,
                running_job: l.running_job,
                last_run: comms::TimeStamp::new(l.last_run),
                last_attempted: comms::TimeStamp::new(l.last_attempted),
                interval: comms::Interval::new(l.interval),
                lorry_timeout: comms::Interval::new(l.lorry_timeout),
                disk_usage: l.disk_usage.map(comms::DiskUsage::new),
                last_run_exit: l.last_run_exit,
                last_run_error: l.last_run_error,
                purge_from_before: comms::TimeStamp::new(l.purge_from_before),
                priority: l.priority,
            };
            return Ok(Some(ret.into()));
        };
        Ok(None)
    }

    #[tracing::instrument(skip_all)]
    /// reset any jobs which were recorded as running the last time lorry shutdown
    pub(crate) async fn reset(&self) -> Result<u64, sqlx::Error> {
        let mut tx = self.0.begin().await?;
        let result = sqlx::query!(
            r#"
WITH running_jobs AS (
    SELECT running_job FROM lorries WHERE running_job IS NOT NULL
)
UPDATE jobs
SET
    exit = -1,
    disk_usage = 0,
    output = 'job was was not completed due to an internal error'
WHERE job_id IN running_jobs;

UPDATE lorries
SET
    running_job = NULL
WHERE running_job IS NOT NULL;
"#
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result.rows_affected())
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_lorry_info(
        &self,
        path: &comms::LorryPath,
    ) -> Result<LorryEntry, sqlx::Error> {
        let l = sqlx::query!("SELECT * FROM lorries WHERE path is ?", path)
            .fetch_one(&self.0)
            .await?;

        // These unwraps should be OK. if the data was uninitilaized in the DB, then it is a program error, not a user error

        let (name, spec): (String, workerlib::LorrySpec) = workerlib::extract_lorry_specs(l.text)
            .unwrap()
            .into_iter()
            .next()
            .unwrap(); // Lorry entry should only ever hold ONE lorry spec
        let ret = LorriesRow {
            path: comms::LorryPath::new(l.path),
            name,
            spec,
            running_job: l.running_job,
            last_run: comms::TimeStamp::new(l.last_run),
            last_attempted: comms::TimeStamp::new(l.last_attempted),
            interval: comms::Interval::new(l.interval),
            lorry_timeout: comms::Interval::new(l.lorry_timeout),
            disk_usage: l.disk_usage.map(comms::DiskUsage::new),
            last_run_exit: l.last_run_exit,
            last_run_error: l.last_run_error,
            purge_from_before: comms::TimeStamp::new(l.purge_from_before),
            priority: l.priority,
        };
        Ok(ret.into())
    }

    //TODO maybe these args could be combined into one LorryRow or something?
    #[tracing::instrument(skip_all)]
    pub(crate) async fn add_to_lorries(
        &self,
        path: &comms::LorryPath,
        text: &std::collections::BTreeMap<&comms::LorryPath, workerlib::LorrySpec>,
        interval: comms::Interval,
        timeout: comms::Interval,
    ) -> Result<SqliteQueryResult, sqlx::Error> {
        let text = serde_yaml::to_string(text).unwrap(); //TODO pass up an error instead
                                                         //TODO

        let now = comms::TimeStamp::new(chrono::Utc::now().timestamp());
        match self.get_lorry_info(path).await {
            Err(_)=>sqlx::query!(
                "INSERT INTO lorries    (path, text, last_run, last_attempted, interval, lorry_timeout, running_job, purge_from_before)
                 VALUES                 (?,    ?,    ?,        ?,              ?,        ?,             ?,           ?)",
                                        path,  text, 0,        0,              interval, timeout,       Option::<i64>::None, now
            ),
            Ok(_)=>
                sqlx::query!("UPDATE lorries SET text=?, interval=?, lorry_timeout=? WHERE path IS ?",text, interval, timeout, path),
        }.execute(&self.0)
        .await
        .map_err(|e| {
            tracing::error!("DB operation failed:{}", e);
            e
        })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_lorries_paths(
        &self,
    ) -> Result<Vec<super::comms::LorryPath>, sqlx::Error> {
        sqlx::query!("SELECT path FROM lorries ORDER BY (max(last_attempted, last_run) + interval)")
            .map(|r| super::comms::LorryPath::new(r.path))
            .fetch_all(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn remove_lorry(
        &self,
        path: &super::comms::LorryPath,
    ) -> Result<SqliteQueryResult, sqlx::Error> {
        sqlx::query!("DELETE FROM lorries WHERE path IS ?", path)
            .execute(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            }) //TODO this map_err is everywhere, it's a bit boilerplatey now, no?
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn set_repo_to_purge(&self) -> Result<SqliteQueryResult, sqlx::Error> {
        let now = comms::TimeStamp::new(chrono::Utc::now().timestamp());

        sqlx::query!("UPDATE lorries SET purge_from_before = ?", now)
            .execute(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_individual_job_records(
        &self,
    ) -> Result<Vec<list_jobs::JobResult>, sqlx::Error> {
        sqlx::query!("SELECT job_id, path, exit,host ,disk_usage FROM jobs ORDER BY started DESC")
            .map(|r| list_jobs::JobResult {
                id: comms::JobId::new(r.job_id),
                path: r.path,
                exit_status: r.exit.map_or(comms::JobExitStatus::Running, |c| {
                    comms::JobExitStatus::Finished(comms::JobFinishedResults {
                        exit_code: c,
                        disk_usage: comms::DiskUsage::new(r.disk_usage.unwrap_or(0)),
                    })
                }),
                host: r.host,
            })
            .fetch_all(&self.0)
            .await
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_amount_of_job_records(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM jobs")
            .fetch_one(&self.0)
            .await
            .map(|r| r.count)
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_amount_of_failing_jobs(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM jobs WHERE exit != 0")
            .fetch_one(&self.0)
            .await
            .map(|r| r.count)
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_amount_of_successful_jobs(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM jobs WHERE exit == 0")
            .fetch_one(&self.0)
            .await
            .map(|r| r.count)
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_mirror_jobs(
        &self,
        mirror_path: &str,
    ) -> Result<Vec<models::Job>, sqlx::Error> {
        // FIXME: Add support for pagination
        sqlx::query!("SELECT job_id, path, started, ended, exit FROM jobs WHERE path = ? ORDER BY started DESC LIMIT 500 ", mirror_path)
            .map(|r| models::Job {
                id: r.job_id,
                path: r.path,
                started: r.started,
                ended: r.ended,
                exit_code: r.exit,
                output: None,
            })
            .fetch_all(&self.0)
            .await
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn get_job_by_id(
        &self,
        job_id: i64,
    ) -> Result<Option<models::Job>, sqlx::Error> {
        // FIXME: Add support for pagination
        sqlx::query!(
            "SELECT job_id, path, started, ended, exit, output FROM jobs WHERE job_id = ?",
            job_id
        )
        .fetch_one(&self.0)
        .await
        .map(|r| {
            Some(models::Job {
                id: r.job_id,
                path: r.path,
                started: r.started,
                ended: r.ended,
                exit_code: r.exit,
                output: Some(r.output),
            })
        })
    }

    /// toggle the priority column on the given lorry so that it will
    pub(crate) async fn toggle_priority_run(
        &self,
        path: &comms::LorryPath,
        state: bool,
    ) -> Result<(), sqlx::Error> {
        sqlx::query!(
            "UPDATE lorries SET priority = ? WHERE path = ?",
            state,
            path
        )
        .execute(&self.0)
        .await
        .map_err(|e| {
            tracing::error!("DB operation failed:{}", e);
            e
        })
        .map(|_| ())
    }

    /// allocate a job for the given lorry using the next available job id,
    /// the hostname should coorespond to the current hostname of the OS and
    /// the process_id should reflect the currently running lorry scheduler
    /// process.
    pub(crate) async fn issue(
        &self,
        path: &str,
        hostname: &str,
        process_id: u32,
    ) -> Result<i64, sqlx::Error> {
        let mut tx = self.0.begin().await?;
        // FIXME: Eliminiate the kill column
        let result = sqlx::query!(
            r#"

    UPDATE lorries SET
        running_job = (SELECT job_id FROM next_job_id)
    WHERE
        path = ?;

    INSERT INTO jobs (
        job_id,
        host,
        pid,
        started,
        updated,
        kill,
        path,
        output
    ) VALUES (
        (SELECT job_id FROM next_job_id), 
        ?,
        ?,
        STRFTIME('%s', 'NOW'), 
        STRFTIME('%s', 'NOW'),
        0,
        ?,
        ''
    );

    SELECT job_id FROM next_job_id;

    UPDATE next_job_id SET
        job_id = (SELECT job_id FROM next_job_id) + 1;

            "#,
            path,
            hostname,
            process_id,
            path
        )
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result.job_id.unwrap())
    }

    /// Record a job's result status within a transaction after issuing a job
    /// from the function call issue above.
    pub(crate) async fn record(
        &self,
        error_message: Option<String>,
        code: i32,
        job_id: i64,
        path: &str,
    ) -> Result<(), sqlx::Error> {
        let output = error_message.clone().unwrap_or_default();
        let last_error = error_message.clone();
        let is_successful = error_message.is_none();
        let mut tx = self.0.begin().await?;
        sqlx::query!(
            r#"
    UPDATE jobs
        SET 
            output = ?,
            updated = STRFTIME('%s', 'NOW'),
            exit = ?,
            ended = STRFTIME('%s', 'NOW'),
            disk_usage = 0
    WHERE
        job_id = ?;

    UPDATE lorries
        SET
            running_job = NULL,
            last_run = STRFTIME('%s', 'NOW'),
            last_run_exit = ?,
            last_successful_run = CASE 
                WHEN ? = true THEN
                    STRFTIME('%s', 'NOW') 
                    ELSE last_successful_run
                END,
            last_run_error = ?,
            disk_usage = 0
        WHERE
            path = ?;
"#,
            output,
            code,
            job_id,
            code,
            is_successful,
            last_error,
            path
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn test_connection(&self) -> Result<(), sqlx::Error> {
        self.0.acquire().await?;
        Ok(())
    }
}

// Several of these fields are unused but maybe be useful further down the line
#[derive(sqlx::FromRow)]
#[allow(dead_code)]
pub(crate) struct JobRow {
    job_id: comms::JobId,
    #[allow(unused)]
    host: String,
    #[allow(unused)]
    pid: i64,
    #[allow(unused)]
    started: comms::TimeStamp,
    #[allow(unused)]
    ended: Option<comms::TimeStamp>,
    updated: comms::TimeStamp,
    kill: bool,
    path: comms::LorryPath,
    #[allow(unused)]
    exit: Option<i64>,
    #[allow(unused)]
    disk_usage: Option<i64>,
    //output: todo!()
}

impl From<JobRow> for comms::JobInfo {
    fn from(value: JobRow) -> Self {
        Self { kill: value.kill }
    }
}

#[derive(sqlx::FromRow, Debug)] //TODO remove FromRow?
struct LorriesRow {
    pub path: comms::LorryPath,
    pub name: String,
    pub spec: workerlib::LorrySpec,
    pub running_job: Option<i64>, //TODO give this its own type?
    pub last_run: comms::TimeStamp,
    pub last_attempted: comms::TimeStamp,
    pub interval: comms::Interval,
    pub lorry_timeout: comms::Interval,
    pub last_run_exit: Option<i64>,
    pub disk_usage: Option<comms::DiskUsage>,
    pub last_run_error: Option<String>, //TODO should probably get its own type
    pub purge_from_before: comms::TimeStamp,
    pub priority: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct LorryEntry {
    pub path: comms::LorryPath,
    pub lorry_name: String,
    pub lorry_spec: workerlib::LorrySpec,
    // identifier of the currently running job
    pub running_job: Option<i64>,
    // the time the job last ran
    pub last_run: comms::TimeStamp,
    // the time a job was last attempted to run, meaning when it began
    pub last_attempted: comms::TimeStamp,
    pub interval: comms::Interval,
    pub lorry_timeout: comms::Interval,
    pub last_run_results: comms::JobExitStatus,
    pub last_run_error: Option<String>,
    pub purge_before: comms::TimeStamp,
    pub priority: bool,
}

impl From<LorriesRow> for LorryEntry {
    fn from(value: LorriesRow) -> Self {
        LorryEntry {
            path: value.path,
            lorry_name: value.name,
            lorry_spec: value.spec,
            running_job: value.running_job,
            last_run: value.last_run,
            last_attempted: value.last_attempted,
            interval: value.interval,
            lorry_timeout: value.lorry_timeout,
            last_run_results: if let Some(e) = value.last_run_exit {
                comms::JobExitStatus::Finished(comms::JobFinishedResults{ exit_code:e, disk_usage: value.disk_usage.expect("If this panics then our DB operatiomns have failed to update these together, which they always should be!") })
            } else {
                comms::JobExitStatus::Running //or, technically, has not been run yet
            },
            last_run_error: value.last_run_error,
            purge_before: value.purge_from_before,
            priority: value.priority,
        }
    }
}

#[derive(thiserror::Error, Debug, serde::Serialize)]
pub(crate) enum FindLorryFromJobError {
    #[error("DB backend access failed")]
    DBOperationError(
        #[from]
        #[serde(serialize_with = "dump_debug")]
        sqlx::Error,
    ),
}
