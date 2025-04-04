//!
//! Configuration for Lorries (not the Lorry programme)
//!
use crate::convoy::{convoy_lorries, load_convoy, Convoy, LoadConvoyError};
use crate::run_backoff;
use crate::scheduler::ConfigReader;
use crate::state_db::StateDatabase;
use crate::url_builder::UrlBuilder;
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;
use url::Url;
use workerlib::backoff::create_backoff;
use workerlib::execute::{execute, CommandBuilder};
use workerlib::workspace::Workspace;

// Path within the working directory where the special Lorry configuration
// will be stored.
pub const CONFGIT_DIR_NAME: &str = "__lorry_confgit";

// TODO: A future optimization should replace git commands here with libgit2
// since it has better security properties and cloning operations are cheap
// for a confgit repository given it's limited size.
mod commands {
    use super::*;

    /// Fetch remote confgit
    pub struct FetchConfgit<'a> {
        pub target_url: &'a url::Url,
        pub git_config_path: &'a Path,
        pub branch_name: &'a str,
    }

    impl CommandBuilder for FetchConfgit<'_> {
        fn build(&self, current_dir: &Path) -> tokio::process::Command {
            let mut cmd = Command::new("git");
            let refspec = format!(
                "+refs/heads/{}:refs/heads/{}",
                self.branch_name, self.branch_name
            );
            cmd.current_dir(current_dir);
            cmd.envs([(
                workerlib::git_config::GIT_CONFIG_GLOBAL,
                self.git_config_path.to_string_lossy().as_ref(),
            )]);
            cmd.args([
                "fetch",
                "--prune",
                "--update-head-ok",
                self.target_url.as_ref(),
                &refspec,
            ]);
            cmd
        }
    }

    /// Reset remote confgit to a certain branch
    pub struct ResetHard<'a> {
        pub branch_name: &'a str,
        pub git_config_path: &'a Path,
    }

    impl CommandBuilder for ResetHard<'_> {
        fn build(&self, current_dir: &Path) -> tokio::process::Command {
            let mut cmd = Command::new("git");
            cmd.current_dir(current_dir);
            cmd.envs([(
                workerlib::git_config::GIT_CONFIG_GLOBAL,
                self.git_config_path.to_string_lossy().as_ref(),
            )]);
            cmd.args(["reset", "--hard", self.branch_name]);
            cmd
        }
    }

    /// Checkout desired confgit branch
    pub struct CheckoutBranch<'a> {
        pub branch_name: &'a str,
        pub git_config_path: &'a Path,
    }

    impl CommandBuilder for CheckoutBranch<'_> {
        fn build(&self, current_dir: &Path) -> tokio::process::Command {
            let mut cmd = Command::new("git");
            cmd.current_dir(current_dir);
            cmd.envs([(
                workerlib::git_config::GIT_CONFIG_GLOBAL,
                self.git_config_path.to_string_lossy().as_ref(),
            )]);
            cmd.args(["checkout", self.branch_name]);
            cmd
        }
    }
}

/// ConfigSource is either a local file system path or a remote URL from which
/// Lorry uses git to clone remote configuration from.
#[derive(Clone)]
pub enum ConfigSource {
    Local(PathBuf),
    Remote {
        // Path to the repository on the remote host
        repository_path: String,
        workspace: Workspace,
        builder: UrlBuilder,
        global_git_config: PathBuf,
        branch_name: String,
        connection_timeout: Duration,
    },
}

impl ConfigSource {
    /// return the path containing Lorry configuration files
    pub fn path(&self) -> PathBuf {
        match self {
            ConfigSource::Local(path_buf) => path_buf.clone(),
            ConfigSource::Remote {
                workspace,
                repository_path: _,
                builder: _,
                global_git_config: _,
                branch_name: _,
                connection_timeout: _,
            } => workspace.repository_path(),
        }
    }

    pub fn resolve(&self) -> Result<Convoy, LoadConvoyError> {
        load_convoy(&self.path())
    }
}

#[derive(thiserror::Error, Debug)]
pub enum ConfigSourceError {
    #[error("DB transaction failed: {0}")]
    DBOperationFailed(#[from] sqlx::Error),

    #[error("Failed to setup configuration workspace: {0}")]
    Workspace(#[from] workerlib::workspace::Error),

    #[error("Failed to synchronize confgit: {0}")]
    Execute(#[from] workerlib::execute::Error),

    #[error("Failed to construct confgit url: {0}")]
    UrlBuilder(#[from] crate::url_builder::Error),

    #[error("Failed to load convoy: {0}")]
    ConvoyLoadFailed(#[from] LoadConvoyError),
}

/// ConfigPoller waits for new configuration to be loaded from the remote source
/// and then populates the database accordingly.
pub struct DBConfigReader {
    pub db: StateDatabase,
    pub config: ConfigSource,
}

impl DBConfigReader {
    /// Pull configuration from the remote configuration repository and update configuration based on it.
    pub async fn read_config(&self) -> Result<(), ConfigSourceError> {
        match &self.config {
            ConfigSource::Local(_) => {}
            ConfigSource::Remote {
                repository_path,
                workspace,
                builder,
                global_git_config,
                branch_name,
                connection_timeout: _,
            } => {
                let authenticated_url = builder.build(repository_path)?;
                update_confgit(
                    workspace,
                    global_git_config.as_path(),
                    &authenticated_url,
                    branch_name,
                )
                .await?;
            }
        };

        let convoy = self.config.resolve()?;
        let lorries_to_add = convoy_lorries(convoy);
        tracing::info!("Resolved {} lorries", lorries_to_add.len());
        let start = std::time::SystemTime::now();
        self.db.update_lorries(lorries_to_add.as_slice()).await?;
        let elapsed = start.elapsed().unwrap();
        tracing::info!("Lorries took: {:?} to load into the database", elapsed);
        Ok(())
    }
}

#[async_trait]
impl ConfigReader for DBConfigReader {
    async fn read(&self) -> Result<(), ConfigSourceError> {
        // TODO: When not using a remote git repository for configuration inotify
        // style file watching should be used instead of polling.
        match self.config {
            ConfigSource::Local(_) => self.read_config().await?,
            ConfigSource::Remote {
                connection_timeout, ..
            } => {
                let mut backoff = create_backoff(connection_timeout);
                // retry read_config for the time specified by timeout
                loop {
                    match self.read_config().await {
                        Ok(()) => break,
                        Err(e) => {
                            tracing::warn!("Caught Error: {:?}", e);
                            run_backoff(&mut backoff).await.map_err(|_| e)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

async fn update_confgit(
    workspace: &Workspace,
    git_config_path: &Path,
    authenticated_url: &Url,
    branch_name: &str,
) -> Result<(), ConfigSourceError> {
    // fetch confgit source
    execute(
        &commands::FetchConfgit {
            target_url: authenticated_url,
            git_config_path,
            branch_name,
        },
        &workspace.repository_path(),
    )
    .await?;
    // checkout correct branch
    execute(
        &commands::CheckoutBranch {
            branch_name,
            git_config_path,
        },
        &workspace.repository_path(),
    )
    .await?;

    // Reset working path
    execute(
        &commands::ResetHard {
            branch_name,
            git_config_path,
        },
        &workspace.repository_path(),
    )
    .await?;
    Ok(())
}
