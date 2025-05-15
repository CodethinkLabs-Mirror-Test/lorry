//!
//! Fetch git sources into a workspace
//!

use crate::execute::{execute, Command, CommandBuilder, Error as ExecutionError, GitOperation};
use crate::redact::redact;
use crate::remote::Ref;
use git2::{Error as GitError, FetchOptions, FetchPrune, Repository};
use std::path::Path;

const ALL_HEADS: &str = "+refs/heads/*:refs/heads/*";
const ALL_TAGS: &str = "+refs/tags/*:refs/tags/*";

/// Fetch all refs from the an upstream source into a file system directory
struct FetchCommand<'a> {
    pub url: &'a url::Url,

    // Path to the global git configuration file
    pub config_path: &'a Path,
    pub ref_names: Option<&'a [Ref]>,
}

impl CommandBuilder for FetchCommand<'_> {
    fn build(&self, current_dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(current_dir);
        let mut args = vec![
            String::from("--bare"),
            String::from("fetch"),
            String::from("--no-tags"),
            // String::from("--prune"),
            self.url.to_string(),
        ];
        cmd.envs([(
            crate::git_config::GIT_CONFIG_GLOBAL,
            self.config_path.to_string_lossy().as_ref(),
        )]);

        if let Some(ref_names) = self.ref_names {
            args.extend(ref_names.iter().map(|remote_ref| remote_ref.git_ref_spec()));
        } else {
            args.extend(vec![String::from(ALL_HEADS), String::from(ALL_TAGS)])
        }

        cmd.args(args);
        cmd
    }
}

/// Fetch a remote with libgit2
pub struct FetchOperation<'a> {
    pub workspace: &'a crate::workspace::Workspace,
    pub target_url: &'a url::Url,
    pub ref_names: Option<&'a [Ref]>,
}

impl GitOperation for FetchOperation<'_> {
    async fn execute(&self) -> Result<(), ExecutionError> {
        let git_repository_path = self
            .workspace
            .repository_path()
            .to_string_lossy()
            .to_string();
        let is_bare = self.workspace.is_bare();
        let ref_names = if let Some(ref_names) = self.ref_names {
            ref_names
                .iter()
                .map(|ref_name| ref_name.git_ref_spec())
                .collect()
        } else {
            vec![String::from(ALL_HEADS), String::from(ALL_TAGS)]
        };

        let upstream_url = self.target_url.clone();

        let handle = tokio::task::spawn_blocking(move || {
            let repository = if is_bare {
                Repository::open_bare(git_repository_path)?
            } else {
                Repository::open(git_repository_path)?
            };
            let mut remote = repository.remote_anonymous(upstream_url.as_str())?;
            remote.fetch(
                ref_names.as_slice(),
                Some(
                    FetchOptions::new()
                        .prune(FetchPrune::On)
                        .custom_headers(&[crate::LORRY_VERSION_HEADER]),
                ),
                None,
            )?;
            Ok::<(), ExecutionError>(())
        });
        handle.await.unwrap()?;
        Ok(())
    }
}

/// An error occurred while fetching from the upstream repository
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Error fetching with git binary
    #[error("Error fetching with the Git binary: {0}")]
    Command(#[from] ExecutionError),

    /// Error fetching with libgit2
    #[error("Error fetching with Libgit2: {0}")]
    Git(#[from] GitError),
}

/// Mirrors a git repo by pulling down the upstream. Depending on the
/// configuration it will use libgit2 or the git binary
pub struct Fetch<'a> {
    /// The repository on disk to fetch into
    pub git_repo: &'a crate::workspace::Workspace,
    /// URL of the server being fetched from, must be a git compliant URL
    pub target_url: &'a url::Url,
    /// Whether to use git binary or libgit2 as the engine for fetch operations
    pub use_git_binary: Option<bool>,
    /// The path to Lorry's git configuration
    pub git_config_path: &'a Path,
    /// Refs to pull from
    pub refs: Option<&'a [Ref]>,
}

impl Fetch<'_> {
    async fn fetch_with_git(&self) -> Result<(), Error> {
        tracing::debug!("running FetchCommand command");
        execute(
            &FetchCommand {
                url: self.target_url,
                config_path: self.git_config_path,
                ref_names: self.refs,
            },
            &self.git_repo.repository_path(),
        )
        .await?;
        Ok(())
    }

    async fn fetch_with_libgit2(&self) -> Result<(), Error> {
        // FIXME: Replace with GitOp executor above
        let git_repo_thread = self
            .git_repo
            .repository_path()
            .to_string_lossy()
            .to_string();
        let upstream_url_thread = self.target_url.to_string();
        let ref_names = if let Some(ref_names) = self.refs {
            ref_names
                .iter()
                .map(|ref_name| ref_name.git_ref_spec())
                .collect()
        } else {
            vec![String::from(ALL_HEADS), String::from(ALL_TAGS)]
        };
        let handle = tokio::task::spawn_blocking(move || {
            let repository = Repository::open(git_repo_thread).unwrap();
            let mut remote = repository.remote_anonymous(&upstream_url_thread).unwrap();
            remote.fetch(
                ref_names.as_slice(),
                Some(
                    FetchOptions::new()
                        .prune(FetchPrune::On)
                        .custom_headers(&[crate::LORRY_VERSION_HEADER]),
                ),
                None,
            )
        });
        handle.await.unwrap()?;
        Ok(())
    }

    /// Fetch refs and git objects from a target repository
    ///
    /// Switches the engine used for fetch operations depending on arguments.
    /// Git binary | Libgit2
    pub async fn fetch(&self) -> Result<(), Error> {
        if self
            .use_git_binary
            .is_some_and(|use_git_binary| use_git_binary)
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

#[cfg(test)]
mod test {
    use super::*;
    use crate::git_config::Config;
    use crate::test_server::{spawn_test_server, TestBuilder};

    #[tokio::test]
    async fn test_fetch_git_binary() {
        let test = TestBuilder::default()
            .git_config()
            .test_repo("hello.git")
            .workspace("test_fetch");
        let test_repo = test.test_repo.unwrap();
        let git_config_path = test.git_config.unwrap();
        let repos_dir = test.dir.join("repos");
        let address = spawn_test_server(repos_dir.as_path(), &[test_repo.clone()])
            .await
            .unwrap();
        let fetch = Fetch {
            git_repo: &test.workspace.unwrap(),
            target_url: &test_repo.address(&address),
            use_git_binary: Some(true),
            git_config_path: git_config_path.as_path(),
            refs: None,
        };
        fetch.fetch().await.unwrap();
    }

    #[tokio::test]
    async fn test_fetch_libgit2() {
        let test = TestBuilder::default()
            .test_repo("hello.git")
            .workspace("test_fetch");
        let test_repo = test.test_repo.unwrap();
        let git_config_path = test.dir.join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup(
                ("Lorry", "hello@example.org"),
                1,
                false,
                Some("HTTP/2"),
                Path::new("/dev/null"),
                None,
            )
            .unwrap();
        let repos_dir = test.dir.join("repos");
        let address = spawn_test_server(repos_dir.as_path(), &[test_repo.clone()])
            .await
            .unwrap();
        let fetch = Fetch {
            git_repo: &test.workspace.unwrap(),
            target_url: &test_repo.address(&address),
            use_git_binary: Some(false),
            git_config_path: git_config_path.as_path(),
            refs: None,
        };
        fetch.fetch().await.unwrap();
    }

    #[tokio::test]
    async fn fetch_git_with_refs() {
        let test = TestBuilder::default()
            .test_repo("hello.git")
            .workspace("test_fetch");
        let test_repo = test.test_repo.unwrap();
        let git_config_path = test.dir.join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup(
                ("Lorry", "hello@example.org"),
                1,
                false,
                Some("HTTP/2"),
                Path::new("/dev/null"),
                None,
            )
            .unwrap();
        let repos_dir = test.dir.join("repos");
        let address = spawn_test_server(repos_dir.as_path(), &[test_repo.clone()])
            .await
            .unwrap();
        let refs = vec![Ref(String::from("refs/heads/main"))];
        let fetch = Fetch {
            git_repo: &test.workspace.unwrap(),
            target_url: &test_repo.address(&address),
            use_git_binary: Some(false),
            git_config_path: git_config_path.as_path(),
            refs: Some(refs.as_slice()),
        };
        fetch.fetch().await.unwrap();
    }
}
