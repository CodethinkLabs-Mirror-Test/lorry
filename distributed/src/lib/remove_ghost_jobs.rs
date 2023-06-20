// It is potentially possible that a worker stop working on a job and not notify the controller
// This could happen due to a crash, or the worker being forcibly stopped.
// This will result in the lorry being marked as in progress in the database, blocking them from being mirrored again
// because the controller will be unable to issue the approprate job
// If this occurs, the administrator should call this endpoint, which will scan for any suspiciously long-running jobs
// and mark them as un-run, allowing them to be issued again

//TODO add a test for this endpoint#
//TODO call this on startup; when we are started there is the possibility a job was running when the whole system was previously shut down
// Which would leave a job as a ghost

use axum::extract::State;
use reqwest::StatusCode;

use super::comms::JobId;

use super::state_db;

#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn remove_ghost_jobs(
    State((db, app_settings)): State<(state_db::StateDatabase, super::ControllerSettings)>,
) -> Result<String, GhostBustingError> {
    let running_jobs = db
        .get_running_jobs()
        .await
        .map_err(GhostBustingError::CouldNotGetRunningJobs)?;
    let current_time: super::comms::TimeStamp = db.get_current_time().await;

    let (mut ghost_jobs, mut errored_finding_info) = (
        Vec::<super::state_db::JobRow>::new(),
        Vec::<(JobId, String, sqlx::Error)>::new(),
    );

    for job_id in running_jobs {
        let job_info = db.get_job_info(job_id).await;
        match job_info {
            Ok(job_info) => {
                let last_updated = job_info.updated;
                let lorry_info = db.get_lorry_info(&job_info.path).await;

                match lorry_info {
                    Ok(lorry_info) => {
                        let ghost_timout: super::comms::Interval = lorry_info.interval * 2; // I figure this is a good default; if a job has handged so long it has missed two mirroing cycles, it should be safe to assume it is a ghost job
                        let time_since_update: super::comms::Interval = current_time - last_updated;
                        if time_since_update > ghost_timout {
                            ghost_jobs.push(job_info)
                        }
                    }
                    Err(e) => errored_finding_info.push((job_id, job_info.path, e)),
                }
            }
            Err(e) => errored_finding_info.push((job_id, "FAILED TO GET JOB PATH".to_string(), e)),
        }
    }

    for ghost_job in ghost_jobs {
        //TODO can we squash some of these together to naot have as may `if let`s?
        if let Err(e) = db.set_kill_job(ghost_job.job_id, true).await {
            errored_finding_info.push((ghost_job.job_id, ghost_job.path, e));
            continue;
        }
        if let Err(e) = db
            .append_to_job_output(ghost_job.job_id, "\nTERMINATED DUE TO GHOST TIMEOUT")
            .await
        {
            errored_finding_info.push((ghost_job.job_id, ghost_job.path, e));
            continue;
        }

        if let Err(e) = db
            .set_job_exit(
                ghost_job.job_id,
                super::comms::JobFinishedResults {
                    exit_code: 127,
                    disk_usage: super::comms::DiskUsage::new(-1),
                },
                current_time,
            )
            .await
        {
            errored_finding_info.push((ghost_job.job_id, ghost_job.path, e));
            continue;
        }

        if let Err(e) = db.set_running_job(&ghost_job.path, None).await {
            errored_finding_info.push((ghost_job.job_id, ghost_job.path, e));
            continue;
        }

        tracing::info!(
            "Successfully halted ghost job {} ({})",
            ghost_job.job_id,
            ghost_job.path
        );
    }

    if errored_finding_info.is_empty() {
        Ok("Ghost jobs successfully halted".to_string())
    } else {
        Err(GhostBustingError::FailedToRemoveGhostJobs(
            errored_finding_info,
        ))
    }
}

#[derive(thiserror::Error, Debug)]
pub(crate) enum GhostBustingError {
    #[error(transparent)]
    CouldNotGetRunningJobs(sqlx::Error),

    #[error("There were errors trying to ascertain if the following job were ghosts, or in trying to stop them:")]
    FailedToRemoveGhostJobs(Vec<(JobId, String, sqlx::Error)>), //TODO also supply whcih ghost jobs were sucessfully stopped
}
impl axum::response::IntoResponse for GhostBustingError {
    fn into_response(self) -> axum::response::Response {
        let (status, err_msg) = match self {
            GhostBustingError::CouldNotGetRunningJobs(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("There were errors in ascertaining if the following jobs were ghosts, or in trying to stop them: {}", e),
            ),
            GhostBustingError::FailedToRemoveGhostJobs(e) =>(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("There was an error trying to find what jobs are currently running: {:?}", e),       
            ),
        };

        (status, axum::Json(serde_json::json!({ "error": err_msg }))).into_response()
    }
}
