//!
//! Initialize a local repository
//!

use git2::{Repository, RepositoryInitOptions};
use std::path::{Path, PathBuf};

use crate::git_config::DEFAULT_GIT_BRANCH;

#[allow(dead_code)]
#[derive(thiserror::Error, Debug)]
pub(crate) enum PrepareLocalRepoError {
    #[error("libgit2 Error {0}")]
    Libgit2(#[from] git2::Error),
}

/// Helper struct for initializing a local repository
///
/// A repository on a local downstream is structured as:
/// <base-dir>/group/subgroups/project/git-repository/<git-repo>
///
/// Raw files are not supported for local downstream/
#[derive(Clone, Debug)]
pub struct LocalRepositoryBuilder {
    /// Path to the root directory of all mirrors stored locally
    pub base_dir: PathBuf,
    /// Default branch of the repository
    pub head: String,
    /// Description of the repository
    pub description: Option<String>,
}

// Initialize a local git repository for local downstream
impl LocalRepositoryBuilder {
    /// Local repository defaults
    pub fn new(base_dir: &Path) -> Self {
        LocalRepositoryBuilder {
            base_dir: base_dir.to_path_buf(),
            head: DEFAULT_GIT_BRANCH.to_string(),
            description: None,
        }
    }

    /// Conditionally skips initialization if the repository already exists
    /// on disk
    pub fn git_directory_is_initialized(&self, dir: &Path) -> bool {
        let test_paths = [
            dir.join("git-repository/HEAD"),
            dir.join("git-repository/config"),
            dir.join("git-repository/objects"),
        ];
        test_paths
            .iter()
            .all(|file_path| std::fs::metadata(file_path.as_path()).is_ok())
    }

    /// Set the default branch of a local repository
    pub fn head(mut self, head: Option<String>) -> Self {
        self.head = if let Some(head) = head {
            head
        } else {
            DEFAULT_GIT_BRANCH.to_string()
        };
        self
    }

    /// Set the description of a local repository
    pub fn description(mut self, description: Option<String>) -> Self {
        self.description = description;
        self
    }

    /// Build the local repository and set the working directory
    /// to the base directory specified in the configuration
    ///
    /// Tag the repository as managed by Lorry.
    #[tracing::instrument(name = "local::build", skip_all)]
    pub fn build(self, repo_path: &str) -> Result<(), git2::Error> {
        let dir = PathBuf::from(format!(
            "{}/{}/git-repository",
            self.base_dir.display(),
            repo_path
        ));
        if !self.git_directory_is_initialized(&dir) {
            tracing::debug!("Creating repository at {:?}...", &dir);

            let mut opts = RepositoryInitOptions::new();
            opts.bare(true);
            opts.workdir_path(&dir);
            opts.initial_head(&self.head);
            if let Some(description) = self.description {
                opts.description(&description);
            }

            let repo = Repository::init_opts(dir, &opts)?;
            repo.config()?.set_bool("lorry.managed", true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod test {

    use tempfile::tempdir;

    use crate::local::LocalRepositoryBuilder;

    #[tokio::test]
    async fn test_initialize_local_repository() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("a/asdf/mirrors");
        let repo_path = "foo/bar";
        LocalRepositoryBuilder::new(&path).build(repo_path).unwrap();

        assert!(path.join("foo/bar/git-repository/HEAD").exists());
        assert!(path.join("foo/bar/git-repository/description").exists());
        assert!(path.join("foo/bar/git-repository/refs/heads").exists())
    }
}
