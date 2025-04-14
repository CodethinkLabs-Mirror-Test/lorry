use std::path::PathBuf;

use workerlib::local::LocalRepositoryBuilder;

use crate::comms;

#[derive(thiserror::Error, Debug)]
pub(crate) enum PrepareLocalRepoError {
    #[error("Failed to initialize repository: {0}")]
    InitalizeRepo(String),
}

/// Create a local downstream server. Initializes a local repository
/// and creates a git-repository directory to use as a bare git repo.
#[derive(Clone, Debug)]
pub struct LocalDownstream {
    pub base_dir: PathBuf,
}

/// Initialize local git repository
///
/// TODO: Implement raw file mirroring
impl LocalDownstream {
    pub(crate) fn prepare_repo(
        &self,
        repo_path: &comms::LorryPath,
        metadata: crate::downstream::RepoMetadata,
    ) -> Result<(), PrepareLocalRepoError> {
        LocalRepositoryBuilder::new(&self.base_dir)
            .head(metadata.head)
            .description(metadata.description)
            .build(&repo_path.to_string())
            .map_err(|e| PrepareLocalRepoError::InitalizeRepo(e.to_string()))?;
        Ok(())
    }
}
