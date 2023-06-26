use super::comms;
use super::state_db;
use axum::{extract::State, http::StatusCode, Json};

// TODO handle failure to parse status_msg
// TODO unsure as to if this is a good way to handle errors. Return status codes? that's not useful to the reciver though.  "Fallible handler"? axum::error_handling::HandleError::new()?

#[axum_macros::debug_handler]
#[tracing::instrument]
pub(crate) async fn update_lorry_status(
    State((db, app_settings)): State<(state_db::StateDatabase, super::ControllerSettings)>,
    Json(status_msg): Json<comms::StatusUpdate>,
) -> Json<<comms::StatusUpdate as comms::Communication>::Response> {
    update_status_body(status_msg, db, app_settings)
        .await
        .map_err(|e| e.trace_error())
        .unwrap_or(
            super::comms::JobInfo { kill: false }, //by default, we'd rather not tell the minion to stop the jobs it's running on
        )
        .into()
}

async fn update_status_body(
    status_msg: comms::StatusUpdate,
    db: state_db::StateDatabase,
    app_settings: super::ControllerSettings,
) -> Result<<comms::StatusUpdate as comms::Communication>::Response, UpdateLorryStatusError> {
    if !status_msg.stdout.is_empty() {
        db.append_to_job_output(status_msg.job_id, &status_msg.stdout)
            .await?;
    }

    let now = db.get_current_time().await;
    db.set_job_updated(status_msg.job_id, now).await?;

    let path = db.find_lorry_running_job(&status_msg.job_id).await?;
    let lorry_info = db.get_lorry_info(&path).await?;

    match status_msg.exit_status {
        comms::JobExitStatus::Finished(exit_status) => {
            tracing::info!("Job ended! (but not neccessarily successfully)");
            let job_output = if !status_msg.exit_status.is_success() {
                let d = db.get_job_output(status_msg.job_id).await?;
                tracing::debug!("Job failed:{}", &d);
                d
            } else {
                //TODO added this for dbug. Should we keep this? Don't know if we want to keep a pile of logs for lorries that have passed OK
                let d = db.get_job_output(status_msg.job_id).await?;
                tracing::info!("It was successful!");
                d
            };

            db.set_running_job(&path, None).await?;

            db.set_job_exit(status_msg.job_id, exit_status, now).await?;

            db.set_lorry_last_run_status(
                &path,
                &exit_status,
                &job_output,
                exit_status.disk_usage,
                now,
            )
            .await?;
        }
        comms::JobExitStatus::Running => {
            if time_to_die(&db, status_msg.job_id, &lorry_info).await? {
                tracing::warn!(
                    "Job {} has been running for too long, marking it to be killed.",
                    status_msg.job_id
                );

                db.set_kill_job(status_msg.job_id, true).await?;
            }
        }
    };

    let obj: comms::JobInfo = db.get_job_info(status_msg.job_id).await?.into();
    tracing::debug!("Returning job = {:?}", obj);
    Ok(obj)
}

async fn time_to_die(
    db: &state_db::StateDatabase,
    job_id: comms::JobId,
    lorry_info: &state_db::LorryEntry,
) -> Result<bool, sqlx::Error> {
    let (started, _ended) = db.get_job_start_and_end_times(job_id).await?;
    let now = db.get_current_time().await;
    let age = now - started;
    Ok(age >= lorry_info.lorry_timeout)
}

#[derive(thiserror::Error, Debug, serde::Serialize)]
pub(crate) enum UpdateLorryStatusError {
    //TODO include actual request that failed?
    #[error("Error occurred during some database operation")]
    DBOperationError(
        #[from]
        #[serde(serialize_with = "super::dump_debug")]
        sqlx::Error,
    ),
    #[error("There was an error trying to find the path (??? TODO what is that)")]
    CouldNotFigureWhichInstanceYouAre(#[from] state_db::FindLorryRunningJobError),
}

impl UpdateLorryStatusError {
    fn trace_error(self) {
        let (status, err_msg) = match self {
            UpdateLorryStatusError::DBOperationError(e) => {
                (StatusCode::INTERNAL_SERVER_ERROR, format!("{}", e))
            }
            //TODO we instead impl IntoResponse on FindLorryRunningJobError and just call that instead?
            UpdateLorryStatusError::CouldNotFigureWhichInstanceYouAre(e) => match e {
                state_db::FindLorryRunningJobError::MultipleLorriesRunningJob(runners) => {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("There are multiple minions runing this job: {:?}", runners),
                    )
                    //TODO is it appropriate to leak values like this? if anything, I want to *LOG* these results, not send them to the lorry!
                }
                state_db::FindLorryRunningJobError::DBOperationError(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!(
                        "DB operation failed when trying to find lorry running this job: {}",
                        e
                    ),
                ),
                state_db::FindLorryRunningJobError::NoLorryRunningThisJob => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "No lorry running this job".to_string(),
                ),
            },
        };
        tracing::error!("Error occured with updating job: {}", err_msg)
        //TODO Supply the lorry path/job ID that had this failure.
        //On the other hand, that data will be part of the span this function call is contained within
        //Inside the StatusUpdate input struct
    }
}
