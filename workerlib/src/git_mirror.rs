use git2::{FetchOptions, FetchPrune, Repository, Error as GitError};
use thiserror::Error;
use utils::command_wrapper::{CommandBuilder, CommandExecutionError};

use crate::{Arguments, InternalGitDirectory};

#[derive(Error, Debug)]
pub enum GitMirrorError {
    /// The git fetch command to the updtream folder failed. The results of the command execution are contained.
    #[error("Could not fetch from upstream")]
    CouldNotFetch {
        source: CommandExecutionError,
        upstream: String,
    },
    #[error(transparent)]
    Command(#[from] CommandExecutionError),
    #[error("libgit2 error")]
    Git(#[from] GitError),
}

/// mirrors a git repo by pulling down the upstream.
pub(crate) async fn fetch_git_repo(
    git_repo: &InternalGitDirectory,
    upstream_url: &str,
    _args: &Arguments,
    check_certificates: bool,
    lfs: Option<bool>,
) -> Result<(), GitMirrorError> {
    let result = tokio::task::block_in_place(move || {
        let repository = Repository::open(git_repo.to_string()).unwrap();
        let mut remote = repository.remote_anonymous(upstream_url).unwrap();
        remote
            .fetch(
                &["+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"],
                Some(FetchOptions::new().prune(FetchPrune::On)),
                None,
            )
    });

    result.map_err(GitMirrorError::Git)?;

    if lfs.is_some_and(|lfs| lfs) {
        if let Err(err) = fetch_lfs_objects(git_repo, upstream_url, check_certificates).await {
            tracing::error!("Failed to fetch LFS objects for {upstream_url}: {err}");
        };
    }
    Ok(())
}

async fn fetch_lfs_objects(
    git_repo: &InternalGitDirectory,
    upstream_url: &str,
    check_certificates: bool,
) -> Result<(), GitMirrorError> {
    CommandBuilder::new("git")
        .args(&["lfs", "install", "--local"])
        .execute(git_repo)
        .await?;
    let mut c = CommandBuilder::new("git").args(&[
        "-c",
        "gc.autodetach=false",
        "lfs",
        "fetch",
        "--all",
        upstream_url,
    ]);
    if !check_certificates {
        c = c.env(&[("GIT_SSL_NO_VERIFY", "true")]);
    }
    c.execute(git_repo).await?;
    Ok(())
}
