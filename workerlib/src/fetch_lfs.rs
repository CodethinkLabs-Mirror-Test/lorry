use crate::execute::{execute, Command, CommandBuilder, Error as ExecutionError};
use crate::redact::redact;
use crate::remote::Ref;
use std::path::Path;

/// Fetch all LFS content from the given refs or everything if none are
/// provided.
struct LfsFetchCommand<'a> {
    pub url: &'a url::Url,

    // Path to the global git configuration file
    pub config_path: &'a Path,
    pub ref_names: Option<&'a [Ref]>,
}

impl CommandBuilder for LfsFetchCommand<'_> {
    fn build(&self, current_dir: &Path) -> Command {
        let mut cmd = Command::new("git-lfs");
        cmd.current_dir(current_dir);
        let mut args = vec![
            String::from("fetch"),
            // NOTE: --all for git-lfs means fetch all reachable objects in any
            // of the matching refs if they are specified or in all refs if none
            // are provided.
            String::from("--all"),
            self.url.to_string(),
        ];
        cmd.envs([(
            crate::git_config::GIT_CONFIG_GLOBAL,
            self.config_path.to_string_lossy().as_ref(),
        )]);

        if let Some(ref_names) = self.ref_names {
            args.extend(ref_names.iter().map(|remote_ref| remote_ref.0.clone()));
        }
        cmd.args(args);
        cmd
    }
}

/// An error occurred while fetching LFS from the upstream repository
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Error fetching with git binary
    #[error("Error invoking git-lfs executable: {0}")]
    Command(#[from] ExecutionError),
}

/// Fetch LFS content from the upstream. NOTE: git-lfs MUST be installed.
pub struct FetchLfs<'a> {
    /// The repository on disk to fetch into
    pub git_repo: &'a crate::workspace::Workspace,
    /// URL of the server being fetched from, must be a git compliant URL
    pub target_url: &'a url::Url,
    /// The path to Lorry's git configuration
    pub git_config_path: &'a Path,
    /// Refs to pull from
    pub refs: Option<&'a [Ref]>,
}

impl FetchLfs<'_> {
    async fn fetch_with_git(&self) -> Result<(), Error> {
        execute(
            &LfsFetchCommand {
                url: self.target_url,
                config_path: self.git_config_path,
                ref_names: self.refs,
            },
            &self.git_repo.repository_path(),
        )
        .await?;
        Ok(())
    }
    pub async fn fetch(&self) -> Result<(), Error> {
        tracing::info!(
            "fetching repository {} with the git binary into {}",
            redact(&self.target_url),
            self.git_repo.repository_path().to_string_lossy(),
        );
        self.fetch_with_git().await
    }
}
