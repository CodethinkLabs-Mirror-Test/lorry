//!
//! Wrapper for running low level git commands and initializing the underlying
//! mirror cache directory on a per-mirror basis
//!

use std::io::Error as IOError;
use std::path::{Path, PathBuf};
use std::process::Command;

use git2::{Error as GitError, Repository, RepositoryInitOptions};

/// Error encountered when initilizing a workspace
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Error while setting up the workspace on disk
    #[error("Workspace Error (IO): {0}")]
    IOError(#[from] IOError),

    /// Libgit2 error
    #[error("Workspace Error: Could not initialize repository: {0}")]
    GitError(#[from] GitError),
}

/// Initialize the internal Lorry workspace reponsible for holding mirror and
/// other relevant data. Workspace also contains a few lightweight methods that
/// can return data about an existing mirror.
///
/// Directory structure:
///
/// git-repository  # bare repository that contains mirrored upstream code
/// raw-files       # git worktree containing files synchronized via LFS
///
/// NOTE: Workspace methods are not asynchronous because these operations are
/// all expected to take place on a single worker thread. Depending on the
/// usage it may be desierable to wrap it in a tokio::Task. Since these are
/// all IO operations and initialization steps blocking should be minimal.
#[derive(Clone, Debug)]
pub struct Workspace(pub PathBuf);

impl Workspace {
    /// Create a new Workspace based on the workdir and Lorry name
    pub fn new(working_dir: &Path, name: &str) -> Self {
        Workspace(working_dir.join(name.replace('/', "_")))
    }

    /// Return the path to the underlying git repository mirror
    pub fn repository_path(&self) -> PathBuf {
        self.0.join("git-repository")
    }

    /// Return the path to the underlying LFS data directory
    pub fn lfs_data_path(&self) -> PathBuf {
        self.0.join("raw-files")
    }

    /// Configure LFS in the underlying Git repo. NOTE: The repository must
    /// already be initialized before running this.
    fn enable_lfs(&self) -> Result<(), Error> {
        // NOTE: using the std command interface here since this package is
        // not async
        Command::new("git")
            .args(["lfs", "install", "--local"])
            .current_dir(self.repository_path().as_path())
            .output()?;
        Ok(())
    }

    fn disable_lfs(&self) -> Result<(), Error> {
        // NOTE: using the std command interface here since this package is
        // not async
        Command::new("git")
            .args(["lfs", "uninstall", "--local"])
            .current_dir(self.repository_path().as_path())
            .output()?;
        Ok(())
    }

    /// Determine if LFS is already setup on this repository by looking at its
    /// git configuration file to see if was setup.
    fn lfs_enabled(&self) -> Result<bool, Error> {
        let repository = Repository::open(self.repository_path())?;
        Ok(repository
            .config()?
            .get_entry("lfs.repositoryformatversion")
            .is_ok())
    }

    /// Determine if the workspace appears to have a configured git repository
    /// already setup within.
    fn git_directory_is_initialized(&self, bare: bool) -> bool {
        let test_paths = if bare {
            [
                self.0.join("git-repository/HEAD"),
                self.0.join("git-repository/config"),
                self.0.join("git-repository/objects"),
            ]
        } else {
            [
                self.0.join("git-repository/.git/HEAD"),
                self.0.join("git-repository/.git/config"),
                self.0.join("git-repository/.git/objects"),
            ]
        };
        test_paths
            .iter()
            .all(|file_path| std::fs::metadata(file_path.as_path()).is_ok())
    }

    /// Return the HEAD of the repository within the workspace, NOTE: If the
    /// workspace as just initialized then the HEAD will always return None.
    pub fn head(&self) -> Option<String> {
        Repository::open(self.0.join("git-repository"))
            .and_then(|repository| {
                repository
                    .head()
                    .map(|head| head.name().unwrap().to_string())
            })
            .ok()
    }

    /// Initialize the internal directories of the workspace if they are
    /// missing otherwise this operation is NOOP. Returns true if the
    /// repository was not already initialized and false if it was setup
    /// already. If bare is specified the repository will be managed as "bare"
    /// otherwise it will checkout repository contents of the main branch in
    /// the repo path.
    #[tracing::instrument(name = "workspace", skip_all)]
    pub fn init_if_missing(&self, enable_lfs: bool, bare: bool) -> Result<bool, Error> {
        [
            self.0.clone(),
            self.0.join("git-repository"),
            self.0.join("raw-files"),
        ]
        .iter()
        .try_fold((), |_, pb| {
            tracing::debug!("ensuring directory: {:?} exists", self.0);
            std::fs::create_dir_all(pb.as_path())
        })?;
        let mut initialized = false;
        if !self.git_directory_is_initialized(bare) {
            let repository_path = self.0.join("git-repository");
            tracing::info!("Initializing new repository at {:?}", repository_path);
            let repository = Repository::init_opts(
                repository_path,
                RepositoryInitOptions::new()
                    .bare(bare)
                    .initial_head(crate::git_config::DEFAULT_GIT_BRANCH),
            )?;
            // Update local config to indicate this repo is managed by Lorry
            repository.config()?.set_bool("lorry.managed", true)?;
            initialized = true;
        }
        if enable_lfs {
            // Ensure LFS is setup
            if !self.lfs_enabled()? {
                tracing::info!("Enabling LFS support for {:?}", self.0);
                self.enable_lfs()?;
            }
        } else {
            // If the user removed LFS support then disable it in the local
            // mirror directory to prevent further LFS operations.
            if self.lfs_enabled()? {
                tracing::info!("Disabling LFS support for {:?}", self.0);
                self.disable_lfs()?;
            }
        };
        tracing::info!("workspace initialized: {:?}", self.repository_path());
        Ok(initialized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    pub fn test_workspace_init() {
        let workdir = tempdir().unwrap();
        let workspace = Workspace(workdir.keep());
        assert!(workspace.init_if_missing(false, true).unwrap());
        // workspace is already setup so this returns false
        assert!(!workspace.init_if_missing(false, true).unwrap());
    }

    #[test]
    pub fn test_workspace_init_lfs() {
        let workdir = tempdir().unwrap();
        let workspace = Workspace(workdir.keep());
        assert!(workspace.init_if_missing(true, true).unwrap());
        // workspace is already setup so this returns false
        assert!(!workspace.init_if_missing(true, true).unwrap());
    }
}
