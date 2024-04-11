use crate::{Arguments, InternalGitDirectory};
use futures::Future;
use thiserror::Error;
use utils::command_wrapper::{CommandBuilder, CommandExecutionError};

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
}

/// mirrors a git repo by pulling down the upstream.
pub(crate) async fn fetch_git_repo(
    git_repo: &InternalGitDirectory,
    upstream_url: &str,
    args: &Arguments,
    check_certificates: bool,
    refspecs: Option<Vec<String>>,
    lfs: Option<bool>,
) -> Result<(), GitMirrorError> {
    let debug = |s: String| async move { logging::debug(&s, &args.transmitter).await };

    let refspecs = refspecs.unwrap_or(vec![
        "refs/heads/*:refs/heads/*".to_owned(),
        "refs/tags/*:refs/tags/*".to_owned(),
    ]);

    let mut c = CommandBuilder::new("git")
        .args(&[
            "-c",
            "gc.autodetach=false",
            "fetch",
            "--prune",
            upstream_url,
        ])
        .args(&refspecs);

    if !check_certificates {
        c = c.env(&[("GIT_SSL_NO_VERIFY", "true")]);
    }

    c.execute(git_repo, debug)
        .await
        .map_err(|e| GitMirrorError::CouldNotFetch {
            source: e,
            upstream: upstream_url.to_owned(),
        })?;

    if lfs.is_some_and(|lfs| lfs) {
        if let Err(err) = fetch_lfs_objects(git_repo, debug, upstream_url, check_certificates).await
        {
            logging::debug(
                format!("Failed to fetch LFS objects for {upstream_url}: {err}"),
                &args.transmitter,
            )
            .await;
        };
    }
    Ok(())
}

async fn fetch_lfs_objects<F: Future<Output = ()>>(
    git_repo: &InternalGitDirectory,
    debug: impl Fn(String) -> F + Copy,
    upstream_url: &str,
    check_certificates: bool,
) -> Result<(), GitMirrorError> {
    CommandBuilder::new("git")
        .args(&["lfs", "install", "--local"])
        .execute(git_repo, debug)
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
    c.execute(git_repo, debug).await?;
    Ok(())
}
