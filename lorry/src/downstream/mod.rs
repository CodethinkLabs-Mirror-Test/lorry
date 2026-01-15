//!
//! Manages the dowstreams used by Lorry2.  This currently means managing the
//! local GitLab server that mirrors are pushed to.
//!
#[cfg(feature = "github")]
pub mod github;
pub mod gitlab;
pub mod local;

use crate::comms;
use local::PrepareLocalRepoError;

/// Metadata about the mirrored repo. Should be reasonably lowest common denominator
#[derive(Debug, Clone)]
pub struct RepoMetadata {
    /// Repo description to display to viewers
    pub description: Option<String>,
}

/// Wrapper for a Lorry downstream host
///
/// On the chosen downstream host, provides a function to create the
/// upstream repository and groups for an active lorry.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum Downstream {
    /// Prepare a Gitlab downstream repository
    GitLab(gitlab::GitLabDownstream),

    #[cfg(feature = "github")]
    /// Prepare a GitHub downstream repository
    GitHub(github::GitHubDownstream),

    /// Prepare a local downstream repository
    Local(local::LocalDownstream),
}

/// Error when preparing a repository
#[derive(thiserror::Error, Debug)]
pub(crate) enum DownstreamError {
    #[error("Failure preparing Gitlab repo: {0}")]
    PrepareGitlabRepo(#[from] gitlab::PrepareRepoError),

    #[cfg(feature = "github")]
    #[error("Failure preparing GitHub repo: {0}")]
    PrepareGitHubRepo(#[from] github::PrepareRepoError),

    #[error("Failure preparing local repo: {0}")]
    PrepareLocalRepo(#[from] PrepareLocalRepoError),
}

impl Downstream {
    /// Create the target git repository for a worker to mirror to.
    pub async fn prepare_repo(
        &self,
        repo_path: &comms::LorryPath,
        metadata: RepoMetadata,
        is_raw_file_mirror: bool,
    ) -> Result<(), DownstreamError> {
        match self {
            Downstream::GitLab(g) => {
                g.prepare_repo(repo_path, metadata, is_raw_file_mirror)
                    .await?
            }
            #[cfg(feature = "github")]
            Downstream::GitHub(g) => {
                // TODO need to drop the user name from the path?
                g.prepare_repo(repo_path, metadata).await?
            }
            Downstream::Local(l) => l.prepare_repo(repo_path, metadata)?,
        }
        Ok(())
    }
}

/// Visibility setting to use when creating a repo. While this is host-dependent,
/// the current implementation should be lowest common denominator.
#[derive(clap::ValueEnum, Copy, Clone, Debug, serde::Deserialize, Default)]
pub enum Visibility {
    /// Repository can be viewed by anyone
    #[serde(rename = "public")]
    Public,

    /// Repository can be viewed by anyone in the organisation
    #[default]
    #[serde(rename = "internal")]
    Internal,

    /// Repository is private
    #[serde(rename = "private")]
    Private,
}

impl From<Visibility> for ::gitlab::api::common::VisibilityLevel {
    fn from(value: Visibility) -> Self {
        match value {
            Visibility::Public => ::gitlab::api::common::VisibilityLevel::Public,
            Visibility::Internal => ::gitlab::api::common::VisibilityLevel::Internal,
            Visibility::Private => ::gitlab::api::common::VisibilityLevel::Private,
        }
    }
}
