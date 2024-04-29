use std::path::Path;

use async_trait::async_trait;
use url::Url;

use crate::comms::{Job, TimeStamp};
use workerlib::{mirror, MirroringError};

/// Params passed into the runner
pub struct Params<'a> {
    pub working_area: &'a Path,
    pub job: &'a Job,
    pub target_url: &'a Url,
    pub mirror_settings: &'a workerlib::Arguments,
}

#[async_trait::async_trait]
/// Runner is responsible for executing mirroring operations from within a
/// worker thread.
pub trait Runner: Send + Sync {
    /// Run the Lorry job returning any failure that happened during the
    /// mirroring operation.
    async fn run(&self, params: &Params) -> Result<(), MirroringError>;
}

/// Default mirror runner used for normal operation
pub struct DefaultRunner;

#[async_trait]
impl Runner for DefaultRunner {
    async fn run(&self, params: &Params) -> Result<(), MirroringError> {
        let lorry_working_area = params
            .working_area
            .join(params.job.lorry_name.replace('/', "_"));
        for repo in ["git-a", "git-b"] {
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
                .map(|last_modified| last_modified < params.job.purge_cutoff)
                .unwrap_or(false); //err on the side of not doing anything

            if delete_this_internal {
                std::fs::remove_dir_all(repo_path).expect("failed to delete internal repo")
            }
        }

        mirror(
            &params.job.lorry_name,
            &params.job.lorry_spec,
            params.target_url,
            params.mirror_settings,
        )
        .await
    }
}
