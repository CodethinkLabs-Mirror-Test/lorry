use std::path::PathBuf;

use git2::{Error as GitError, FetchOptions, FetchPrune, Repository};
use thiserror::Error;
use utils::command_wrapper::{CommandBuilder, CommandExecutionError};
use utils::redact::redact;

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
pub struct Fetch<'a> {
    pub git_repo: &'a crate::workspace::Workspace,
    // URL of the server being fetched from, must be a git compliant URL
    pub target_url: &'a str,
    pub check_certificates: bool,
    pub lfs: Option<bool>,
    pub use_git_binary: Option<bool>,
    pub n_pack_threads: Option<usize>,
    pub git_config_path: PathBuf,
}

impl<'a> Fetch<'a> {
    async fn fetch_with_git(&self) -> Result<(), GitMirrorError> {
        let mut c = CommandBuilder::new("git")
            .env(&[(
                crate::git_config::GIT_CONFIG_GLOBAL,
                &self.git_config_path.to_string_lossy(),
            )])
            .args(&[
                "--bare",
                "-c",
                "gc.autodetach=false",
                "-c",
                format!("pack.threads={}", self.n_pack_threads.unwrap_or(1)).as_str(),
                "fetch",
                "--prune",
                self.target_url,
                "+refs/heads/*:refs/heads/*",
                "+refs/tags/*:refs/tags/*",
            ]);

        if !self.check_certificates {
            c = c.env(&[("GIT_SSL_NO_VERIFY", "true")]);
        }

        let output = c
            .execute(&self.git_repo.repository_path())
            .await
            .map_err(|e| GitMirrorError::CouldNotFetch {
                source: e,
                upstream: self.target_url.to_owned(),
            })?;

        tracing::debug!("git returned: {} {}", output.0, output.1);
        // NOTE: This command uses the repository path of $WORKSPACE/git-repository
        // and the --work-tree of $WORKSPACE/lfs-data.
        if self.lfs.is_some_and(|lfs| lfs) {
            let mut c = CommandBuilder::new("git")
                .env(&[(
                    crate::git_config::GIT_CONFIG_GLOBAL,
                    &self.git_config_path.to_string_lossy(),
                )])
                .args(&[
                    "--bare",
                    "-c",
                    "gc.autodetach=false",
                    "-c",
                    format!("pack.threads={}", self.n_pack_threads.unwrap_or(1)).as_str(),
                    format!(
                        "--work-tree={}",
                        self.git_repo.lfs_data_path().to_string_lossy()
                    )
                    .as_str(),
                    "lfs",
                    "fetch",
                    "--all",
                    self.target_url,
                ]);
            if !self.check_certificates {
                c = c.env(&[("GIT_SSL_NO_VERIFY", "true")]);
            }
            c.execute(self.git_repo.repository_path()).await?;
        }

        Ok(())
    }

    async fn fetch_with_libgit2(&self) -> Result<(), GitMirrorError> {
        let git_repo_thread = self
            .git_repo
            .repository_path()
            .to_string_lossy()
            .to_string();
        let upstream_url_thread = self.target_url.to_string();
        let handle = tokio::task::spawn_blocking(move || {
            let repository = Repository::open(git_repo_thread).unwrap();
            let mut remote = repository.remote_anonymous(&upstream_url_thread).unwrap();
            remote.fetch(
                &["+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"],
                Some(FetchOptions::new().prune(FetchPrune::On)),
                None,
            )
        });
        handle.await.unwrap().map_err(GitMirrorError::Git)?;
        Ok(())
    }

    pub async fn fetch(&self) -> Result<(), GitMirrorError> {
        if self
            .use_git_binary
            .is_some_and(|use_git_binary| use_git_binary)
            || self.lfs.is_some_and(|lfs| lfs)
        {
            tracing::info!(
                "fetching repository {} with the git binary into {}",
                redact(&self.target_url),
                self.git_repo.repository_path().to_string_lossy(),
            );
            self.fetch_with_git().await
        } else {
            tracing::info!(
                "fetching repository {} with libgit2 into {}",
                redact(&self.target_url),
                self.git_repo.repository_path().to_string_lossy(),
            );
            self.fetch_with_libgit2().await
        }
    }
}
