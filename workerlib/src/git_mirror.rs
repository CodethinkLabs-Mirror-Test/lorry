use thiserror::Error;

use crate::{
    command_wrapper::{CommandBuilder, CommandExecutionError},
    Arguments, InternalGitDirectory,
};

#[derive(Error, Debug)]
pub enum GitMirrorError {
    /// The git fetch command to the updtream folder failed. The results of the command execution are contained.
    #[error("Could not fetch from upstream")]
    CouldNotFetch {
        source: CommandExecutionError,
        upstream: String,
    },
}
/// mirrors a git repo by pulling down the upstream.
pub(crate) fn fetch_git_repo(
    git_repo: &InternalGitDirectory,
    upstream_url: &str,
    args: &Arguments,
    check_certificates: bool,
) -> Result<(), GitMirrorError> {
    {
        let mut c = CommandBuilder::new("git").args(&[
            "-c",
            "gc.autodetach=false",
            "fetch",
            "--prune",
            upstream_url,
            "+refs/heads/*:refs/heads/*",
            "+refs/tags/*:refs/tags/*",
        ]);

        if !check_certificates {
            c = c.env(&[("GIT_SSL_NO_VERIFY", "true")]);
        }

        c.execute(git_repo)
    }
    .map_err(|e| GitMirrorError::CouldNotFetch {
        source: e,
        upstream: upstream_url.to_owned(),
    })?;
    Ok(())
}
