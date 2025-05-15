//!
//! Execute internal commands ([tokio::process::Command]) (e.g. `git reset --hard`)
//!

use std::path::Path;
pub use tokio::process::Command;

use crate::redact;

/// Error encountered when shelling out to the git binary for some reason
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Program failed to open a subprocess.
    #[error("Unable to run subcommand {command}")]
    IO {
        /// Command for subprocess
        command: String,
        /// Error from building subprocess
        source: std::io::Error,
    },

    /// The subprocess ran to completion but returned a failure code.
    #[error("Command {command:?} failed with STDERR: {stderr}")]
    CommandError {
        /// Executed subprocess
        command: String,
        /// Exit status
        status: std::process::ExitStatus,
        /// Stderr from executed command
        stderr: String,
        /// Stdout from executed command
        stdout: String,
    },

    /// Libgit2 Failure
    #[error("Libgit2 Failure: {0}")]
    Libgit2(#[from] git2::Error),
}

impl Error {
    /// Return the underlying process status code if applicable
    pub fn status(&self) -> Option<i32> {
        if let Error::CommandError {
            command: _,
            status,
            stderr: _,
            stdout: _,
        } = self
        {
            status.code()
        } else {
            None
        }
    }
}

/// Wrapper trait to generate commands for Lorry
pub trait CommandBuilder {
    /// Build the command for git processes and execute from the current
    /// directory
    fn build(&self, current_dir: &Path) -> Command;
}

#[tracing::instrument(name = "execute", skip_all)]
/// Build the command and execute it returning its stdout/stderr or an error
pub async fn execute<T>(builder: &T, current_dir: &Path) -> Result<(String, String), Error>
where
    T: CommandBuilder,
{
    let mut cmd = builder.build(current_dir);
    cmd.stdin(std::process::Stdio::null());
    let child_process_output = cmd.output().await.map_err(|e| Error::IO {
        command: format!("{:?}", cmd),
        source: e,
    })?;
    let succeeded = child_process_output.status.success();
    let out = String::from_utf8_lossy(&child_process_output.stdout);
    let err = String::from_utf8_lossy(&child_process_output.stderr);
    tracing::debug!(
        "Command:{:?} \n Exit code:{:?} \n Stdout: {}, Stderr: {} \n",
        cmd,
        child_process_output.status.code(),
        out,
        err,
    );
    if !succeeded {
        tracing::debug!(
            "Failed to run {:?}, Status was: {:?}, Stdout was:\n{:?},Stderr was:\n{:?}",
            cmd,
            child_process_output.status.code(),
            out,
            err
        );
        Err(Error::CommandError {
            status: child_process_output.status,
            stdout: redact::redact(&out.to_string()),
            stderr: redact::redact(&err.to_string()),
            command: redact::redact(&format!("{:?}", cmd)),
        })
    } else {
        Ok((out.to_string(), err.to_string()))
    }
}

/// Wrapper around a Git operation similiar to CommandBuilder but using libgit2
/// rather than depending on the Git binary. Note that this is not async.
pub trait GitOperation {
    fn execute(&self) -> impl std::future::Future<Output = Result<(), Error>> + Send;
}
