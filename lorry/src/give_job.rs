use std::error::Error as StdError;

use crate::comms;
use crate::comms::Job;
use crate::comms::TimeStamp;
use crate::downstream;
use crate::scheduler::JobPoller;
use crate::scheduler::Recorder;
use crate::state_db;
use crate::state_db::LorryEntry;
use crate::state_db::StateDatabase;
use crate::web::ControllerSettings;
use crate::worker::JobResult;
use async_trait::async_trait;
use workerlib::lorry_specs::SingleLorry;

/// issue a job for the given lorry
/// FIXME: this operation needs to be moved into a transaction
pub async fn issue_job(
    db: &state_db::StateDatabase,
    lorry_row: state_db::LorryEntry,
    app_settings: &ControllerSettings,
    // job_request: &comms::JobRequest,
    // now: comms::TimeStamp,
) -> Result<comms::Job, JobGivingError> {
    // FIXME
    let now = comms::TimeStamp::new(chrono::Utc::now().timestamp());
    let job_request = comms::JobRequest {
        host: "localhost".to_string(),
        pid: 0,
    };

    let metadata = get_repo_metadata(&lorry_row)
        .await
        .map_err(|e| JobGivingError::FailedToGetUpstreamMetadata(e, lorry_row.path.clone()))?;

    let path = lorry_row.path;
    app_settings
        .downstream
        .prepare_repo(&path, metadata)
        .await
        .map_err(|e| JobGivingError::PreparingDownstreamError(e, path.clone()))?;
    // FIXME: replace with primary key or rowid
    let new_job_id = db
        .get_next_job_id()
        .await
        .map_err(|e| JobGivingError::DBOperationErrorDuringIssue(e, path.clone()))?;
    db.set_running_job(&path, Some(new_job_id))
        .await
        .map_err(|e| JobGivingError::DBOperationErrorDuringIssue(e, path.clone()))?;
    db.add_new_job(new_job_id, &job_request.host, job_request.pid, &path, now)
        .await
        .map_err(|e| JobGivingError::DBOperationErrorDuringIssue(e, path.clone()))?;
    Ok(comms::Job {
        lorry_name: lorry_row.lorry_name,
        lorry_spec: lorry_row.lorry_spec,
        id: new_job_id,
        path,
        purge_cutoff: lorry_row.purge_before,
        insecure: app_settings.downstream.insecure(),
        mirror_server_base_url: app_settings.downstream.mirror_base_url(),
    })
}

//TODO This as well as a bunch of other functions needs a rename to be more descriptive
async fn get_repo_metadata(
    lorry_row: &state_db::LorryEntry,
) -> Result<downstream::RepoMetadata, Box<dyn std::error::Error + Send>> {
    let (host_name, metadata) = get_single_repo_metadata(&lorry_row.lorry_spec)
        .await
        .map(|(h, m)| (h.unwrap_or("".to_string()), m))?;

    let metadata = if !host_name.is_empty() {
        downstream::RepoMetadata {
            head: metadata.head,
            description: metadata
                .description
                .map(|d| format!("{}: {}", host_name, d)),
        }
    } else {
        metadata
    };

    Ok(metadata)
}

//TODO this fn is a mess of repeatedly matching the same thing, clean it up...
//TODO This is a source of a frustrating amount of Option<>s,
async fn get_single_repo_metadata(
    lorry_spec: &workerlib::LorrySpec,
) -> Result<(Option<String>, downstream::RepoMetadata), Box<dyn std::error::Error + Send>> {
    //TODO original asserts that  lorry_spec.from_trovehost was not set yet.

    let url = match lorry_spec {
        workerlib::LorrySpec::Git(SingleLorry {
            url,
            check_ssl_certificates: _,
            refspecs: _,
            lfs: _,
            gc: _,
        }) => Some(url),
        workerlib::LorrySpec::RawFiles(_) => None,
        workerlib::LorrySpec::Tarball(SingleLorry {
            url,
            check_ssl_certificates: _,
            refspecs: _,
            lfs: _,
            gc: _,
        }) => Some(url),
    }; //TODO python code has .strip(): is that necessary or just defensive?

    let (host_name, repo_path) = url
        .and_then(|url| {
            match lorry_spec {
                workerlib::LorrySpec::Git(_) => {
                    //test URL is a valid Git URL. This is of the form:
                    //user@host:path, host:path.  Path must not start with '//' as that indicates a real URL.
                    fancy_regex::Regex::new(r"^(?:[^:@/]+@)?([^:@/]+):(?!//)") //TODO precompile this so it isn't recompiled every request
                        .unwrap()
                        .captures(url).expect("Don't this this is supposed to throw an *error*; fails ot match are Ok(None)")
                    .map(
                       |matches|(
                            matches.get(1).unwrap().as_str().to_string(), //TODO this probably needs some validation
                            matches.get(0).unwrap().as_str().to_string(),
                        ))
                    },
                _ => None,
            }
            .or_else(|| {
                reqwest::Url::parse(url).ok().map(|url_obj| {
                    (
                        url_obj.host().unwrap().to_string(),
                        url_obj.path().trim_matches('/').to_string(),
                    )
                })
            })
        })
        .unzip();

    let metadata = match lorry_spec {
        workerlib::LorrySpec::Git(_) => match url {
            None => downstream::RepoMetadata {
                head: None,
                description: None,
            },
            Some(url) => downstream::RepoMetadata {
                head: utils::command_wrapper::CommandBuilder::new("git")
                    .args(&["ls-remote", "--symref", "--"])
                    .arg(url)
                    .arg("HEAD")
                    .execute(std::env::current_dir().unwrap())
                    .await
                    .ok()
                    .and_then(|(o, _)| {
                        fancy_regex::Regex::new(r"^ref: refs/heads/([^\s]+)\tHEAD\n")
                            .expect("Static regex is maformed!") //TODO precompile these regii rather than recompile every request
                            .captures(&o)
                            .expect("Don't see how this can error on an non-malformed expression")
                            .and_then(|m| m.get(1))
                            .map(|m| m.as_str().to_string())
                    }),
                description: repo_path,
            },
        },

        workerlib::LorrySpec::RawFiles(_) => downstream::RepoMetadata {
            head: Some(workerlib::DEFAULT_BRANCH_NAME.to_string()),
            description: repo_path,
        },

        workerlib::LorrySpec::Tarball(_) => downstream::RepoMetadata {
            head: Some(workerlib::DEFAULT_BRANCH_NAME.to_string()),
            description: repo_path,
        },
    };
    Ok((host_name, metadata))
}

#[derive(thiserror::Error, Debug)]
pub(crate) enum JobGivingError {
    #[error("Error occurred during some database operation while issuing a job")]
    DBOperationErrorDuringIssue(sqlx::Error, comms::LorryPath),

    #[error("Error occurred when trying to get metadata about the repo from upstream")]
    FailedToGetUpstreamMetadata(Box<dyn std::error::Error + Send>, comms::LorryPath),

    #[error("Failed to prepare downstream repo")]
    PreparingDownstreamError(Box<dyn std::error::Error + Send>, comms::LorryPath),
}

/// Adapter for recording jobs into the Lorry state database
pub struct DBRecorder(pub StateDatabase);

#[async_trait]
impl Recorder for DBRecorder {
    async fn record(&self, result: &JobResult) -> Result<(), Box<dyn StdError>> {
        // TODO: fixup this API now that the design has changed
        // TODO: These should happen in a transaction
        let mut exit_code: i64 = 0;
        let mut output: Option<String> = None;
        if let Some(err) = &result.2 {
            output = Some(err.to_string());
            self.0
                .append_to_job_output(result.1.id, &err.to_string())
                .await?;
            exit_code = -1;
        }
        let now = crate::comms::TimeStamp::new(chrono::Utc::now().timestamp());
        self.0.set_job_updated(result.1.id, now).await?;
        self.0.set_running_job(&result.1.path, None).await?;
        let results = crate::comms::JobFinishedResults {
            exit_code,
            // FIXME: There isn't any reason to record disk usage on a per-job
            // basis so I'm manually setting this to zero for now.
            disk_usage: crate::comms::DiskUsage::new(0),
        };
        self.0.set_job_exit(result.1.id, results, now).await?;
        self.0
            .set_lorry_last_run_status(
                &result.1.path,
                &results,
                &output.unwrap_or("".to_string()),
                crate::comms::DiskUsage::new(0),
                now,
            )
            .await?;
        Ok(())
    }
}

/// Adapter to request jobs from the lorry state database
pub struct DBPoller(pub StateDatabase, pub ControllerSettings);

#[async_trait]
impl JobPoller for DBPoller {
    async fn next(&self) -> Result<Option<LorryEntry>, Box<dyn StdError>> {
        if let Some(lorry) = self.0.next().await? {
            let lorry_path = lorry.path.clone();
            if lorry.priority {
                // toggle off priority if it was set to prevent the job
                // from running immediately after it was issued.
                self.0.toggle_priority_run(&lorry_path, false).await?;
            };
            return Ok(Some(lorry));
        };
        Ok(None)
    }

    async fn issue(&self, entry: &LorryEntry) -> Result<Job, Box<dyn StdError>> {
        let now = TimeStamp::new(chrono::Utc::now().timestamp());
        let lorry_path = entry.path.clone();
        self.0.set_last_attempted_time(&lorry_path, now).await?;
        let job = issue_job(&self.0, entry.clone(), &self.1).await?;
        Ok(job)
    }
}
