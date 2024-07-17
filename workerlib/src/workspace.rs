use std::io::Error as IOError;
use std::path::{Path, PathBuf};

use git2::{Error as GitError, Repository};

/// Error encountered when initilizing a workspace
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Workspace Error (IO): {0}")]
    IOError(#[from] IOError),
    #[error("Workspace Error: Could not initialize repository: {0}")]
    GitError(#[from] GitError),
}

/// Initialize the internal Lorry workspace reponsible for holding mirror and
/// other relavent data. Workspace also contains a few lightweight methods that
/// can return data about an existing mirror.
///
/// Directory structure:
///
/// git-repository      # bare repository that contains mirrored upstream code
/// lfs-data            # git worktree containing files synchronized via LFS
#[derive(Debug)]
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
        self.0.join("lfs-data")
    }

    /// Determine if the workspace appears to have a configured git repository
    /// already setup within.
    fn git_directory_is_initialized(&self) -> bool {
        [
            self.0.join("git-repository/HEAD"),
            self.0.join("git-repository/config"),
            self.0.join("git-repository/objects"),
        ]
        .iter()
        .fold(true, |is_git_repo, pb| {
            if is_git_repo {
                std::fs::metadata(pb.as_path()).is_ok()
            } else {
                false
            }
        })
    }

    /// return the HEAD of the repository within the workspace, NOTE: If the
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
    /// already.
    pub fn init_if_missing(&self) -> Result<bool, Error> {
        [
            self.0.clone(),
            self.0.join("git-repository"),
            self.0.join("lfs-data"),
        ]
        .iter()
        .try_fold((), |_, pb| {
            tracing::debug!("ensuring directory: {:?} exists", self.0);
            std::fs::create_dir_all(pb.as_path())
        })?;
        if self.git_directory_is_initialized() {
            Ok(false)
        } else {
            let repository_path = self.0.join("git-repository");
            tracing::info!("Initializing new repository at {:?}", repository_path);
            let repository = Repository::init_bare(repository_path)?;
            // update local config to indicate this repo is managed by Lorry
            repository.config()?.set_bool("lorry.managed", true)?;
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    pub fn test_workspace_init() {
        let workdir = tempdir().unwrap();
        let workspace = Workspace(workdir.into_path());
        assert!(workspace.init_if_missing().unwrap());
        // workspace is already setup so this returns false
        assert!(!workspace.init_if_missing().unwrap());
    }
}
