use std::error::Error as StdError;

use crate::comms;
use crate::comms::Job;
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
pub async fn issue_job(
    db: &state_db::StateDatabase,
    lorry_row: state_db::LorryEntry,
    app_settings: &ControllerSettings,
) -> Result<comms::Job, JobGivingError> {
    let path = lorry_row.path;
    // TODO: Due to the desired statelessness of the Lorry controller there is
    // no way to infer the default branch of a given mirror because we would
    // have to reach out either to the mirror on disk or the remote repository.
    //
    // Wire up the worker side to detect the HEAD of the mirror and then
    // configure it here. Although the current use case is that of a single
    // process with full Gitlab access there are security considerations once
    // split between controllers and workers.
    app_settings
        .downstream
        .prepare_repo(
            &path,
            downstream::RepoMetadata {
                head: None,
                description: Some(format!("Mirror: {}", lorry_row.lorry_name)),
            },
        )
        .await
        .map_err(|e| JobGivingError::PreparingDownstreamError(e, path.clone()))?;
    let new_job_id = db
        .issue(
            &path.to_string(),
            &app_settings.hostname,
            app_settings.current_pid,
        )
        .await
        .map_err(|e| JobGivingError::DBOperationErrorDuringIssue(e, path.clone()))?;
    Ok(comms::Job {
        lorry_name: lorry_row.lorry_name,
        lorry_spec: lorry_row.lorry_spec,
        id: comms::JobId(new_job_id),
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
    #[error("Database error occured for lorry {1} while issuing a job: {0}")]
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
        let mut exit_code: i32 = 0;
        let mut output: Option<String> = None;
        if let Some(err) = &result.2 {
            output = Some(err.to_string());
            if let Some(code) = err.status() {
                exit_code = code;
            } else {
                exit_code = -1;
            };
        }
        self.0
            .record(output, exit_code, result.1.id.0, &result.1.path.to_string())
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
        let job = issue_job(&self.0, entry.clone(), &self.1).await?;
        Ok(job)
    }

    async fn cleanup_db(&self) -> Result<(), Box<dyn StdError>> {
        self.0.reset().await?;
        Ok(())
    }
}
