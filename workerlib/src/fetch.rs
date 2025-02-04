//! Fetch git sources into a workspace
//!
use std::path::Path;

use git2::{Direction, Error as GitError, FetchOptions, FetchPrune, Remote, Repository};

use crate::execute::{execute, Command, CommandBuilder, Error as ExecutionError};
use crate::redact::redact;

const ALL_HEADS: &str = "+refs/heads/*:refs/heads/*";
const ALL_TAGS: &str = "+refs/tags/*:refs/tags/*";

/// Fetch all refs from the an upstream source into a file system directory
struct FetchCommand<'a> {
    pub url: &'a url::Url,

    // Path to the global git configuration file
    pub config_path: &'a Path,
    pub ref_names: Option<&'a [String]>,
}

impl FetchCommand<'_> {
    fn args(&self) -> Vec<String> {
        let mut args = vec![
            String::from("--bare"),
            String::from("fetch"),
            String::from("--no-tags"),
            // String::from("--prune"),
            self.url.to_string(),
        ];
        if let Some(ref_names) = self.ref_names {
            args.extend(ref_names.iter().map(|name| format!("+{}:{}", name, name)));
        } else {
            args.extend(vec![String::from(ALL_HEADS), String::from(ALL_TAGS)])
        }
        args
    }
}

impl CommandBuilder for FetchCommand<'_> {
    fn build(&self, current_dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(current_dir);
        cmd.envs([(
            crate::git_config::GIT_CONFIG_GLOBAL,
            self.config_path.to_string_lossy().as_ref(),
        )]);
        cmd.args(self.args());
        cmd
    }
}

/// An error occurred while fetching from the upstream repository
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Error fetching with the Git binary: {0}")]
    Command(#[from] ExecutionError),

    #[error("Error fetching with Libgit2: {0}")]
    Git(#[from] GitError),
}

/// Used to return references from a remote Git server, NOTE that this must
/// be wrapped in a tokio::task since it's network bound and we cannot block
/// the async runtime.
pub struct RemoteRefs<'a>(pub &'a str);

impl RemoteRefs<'_> {
    pub async fn list(&self) -> Result<Vec<String>, GitError> {
        let remote_url = self.0.to_string();
        let worker = tokio::task::spawn_blocking(move || {
            let mut remote = Remote::create_detached(remote_url)?;
            remote.connect(Direction::Fetch)?;
            let ref_names: Vec<String> = remote
                .list()
                .unwrap()
                .iter()
                .filter(|head| {
                    // ignore "peeled" remote refs
                    if head.name().ends_with("^{}") {
                        return false;
                    };
                    // various forges create their own refs such as gitlab
                    // which adds refs/merge-requests/<ID>/.. to a repository's
                    // refs. We don't want these exposed and we're only using
                    // defacto refs/heads | refs/tags. NOTE that it is possible
                    // some remotes use something different that we may want to
                    // support in the future.
                    head.name().starts_with("refs/heads") || head.name().starts_with("refs/tags")
                })
                .map(|head| head.name().to_string())
                .collect();
            Ok::<Vec<String>, GitError>(ref_names)
        });
        worker.await.unwrap()
    }
}

/// Mirrors a git repo by pulling down the upstream. Depending on the
/// configuration it will use libgit2 or the git binary
pub struct Fetch<'a> {
    pub git_repo: &'a crate::workspace::Workspace,

    // URL of the server being fetched from, must be a git compliant URL
    pub target_url: &'a url::Url,

    pub use_git_binary: Option<bool>,
    pub git_config_path: &'a Path,
    pub ref_names: Option<&'a [String]>,
}

impl Fetch<'_> {
    async fn fetch_with_git(&self) -> Result<(), Error> {
        execute(
            &FetchCommand {
                url: self.target_url,
                config_path: self.git_config_path,
                ref_names: self.ref_names,
            },
            &self.git_repo.repository_path(),
        )
        .await?;
        Ok(())
    }

    async fn fetch_with_libgit2(&self) -> Result<(), Error> {
        let git_repo_thread = self
            .git_repo
            .repository_path()
            .to_string_lossy()
            .to_string();
        let upstream_url_thread = self.target_url.to_string();
        let remote_refs = if let Some(ref_names) = self.ref_names {
            Vec::from_iter(ref_names.iter().map(|name| format!("+{}:{}", name, name)))
        } else {
            vec![String::from(ALL_HEADS), String::from(ALL_TAGS)]
        };
        let handle = tokio::task::spawn_blocking(move || {
            let repository = Repository::open(git_repo_thread).unwrap();
            let mut remote = repository.remote_anonymous(&upstream_url_thread).unwrap();
            remote.fetch(
                &remote_refs,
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
    use crate::test_server::{spawn_test_server, TestRepo, EXAMPLE_COMMIT};
    use crate::workspace::Workspace;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_fetch_git_binary() {
        let test_repo = TestRepo((String::from("hello.git"), vec![EXAMPLE_COMMIT.to_string()]));
        let test_dir = tempdir().unwrap();
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup("hello@example.org", 1, false, Path::new("/dev/null"), None)
            .unwrap();
        let repos_dir = test_dir.path().join("repos");
        let test_workspace =
            Workspace::new(test_dir.path().join("workspace").as_path(), "test_fetch");
        test_workspace.init_if_missing(false).unwrap();
        let address = spawn_test_server(repos_dir.as_path(), &[test_repo.clone()])
            .await
            .unwrap();
        let fetch = Fetch {
            git_repo: &test_workspace,
            target_url: &test_repo.address(&address),
            use_git_binary: Some(true),
            git_config_path: git_config_path.as_path(),
            ref_names: None,
        };
        fetch.fetch().await.unwrap();
        let repository = Repository::open_bare(test_workspace.repository_path()).unwrap();
        let mut walk = repository.revwalk().unwrap();
        walk.push_head().unwrap();
        let last_commit_id = walk.next().unwrap().unwrap();
        let last_commit = repository.find_commit(last_commit_id).unwrap();
        let last_commit_message = last_commit.message().unwrap();
        assert!(last_commit_message == "Test Commit: 1/1")
    }

    #[tokio::test]
    async fn fetch_git_binary_with_ref_names() {
        let test_repo = TestRepo((String::from("hello.git"), vec![EXAMPLE_COMMIT.to_string()]));
        let test_dir = tempdir().unwrap();
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup("hello@example.org", 1, false, Path::new("/dev/null"), None)
            .unwrap();
        let repos_dir = test_dir.path().join("repos");
        let test_workspace =
            Workspace::new(test_dir.path().join("workspace").as_path(), "test_fetch");
        test_workspace.init_if_missing(false).unwrap();
        let address = spawn_test_server(repos_dir.as_path(), &[test_repo.clone()])
            .await
            .unwrap();
        let refs = vec![
            String::from("refs/heads/main"),
            // String::from("refs/tags/does-not-exist"),  This will error out
        ];
        let fetch = Fetch {
            git_repo: &test_workspace,
            target_url: &test_repo.address(&address),
            use_git_binary: Some(true),
            git_config_path: git_config_path.as_path(),
            ref_names: Some(&refs),
        };
        fetch.fetch().await.unwrap();
        let repository = Repository::open_bare(test_workspace.repository_path()).unwrap();
        let mut walk = repository.revwalk().unwrap();
        walk.push_head().unwrap();
        let last_commit_id = walk.next().unwrap().unwrap();
        let last_commit = repository.find_commit(last_commit_id).unwrap();
        let last_commit_message = last_commit.message().unwrap();
        assert!(last_commit_message == "Test Commit: 1/1")
    }

    #[tokio::test]
    async fn test_fetch_libgit2() {
        let test_repo = TestRepo((String::from("hello.git"), vec![EXAMPLE_COMMIT.to_string()]));
        let test_dir = tempdir().unwrap();
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup("hello@example.org", 1, false, Path::new("/dev/null"), None)
            .unwrap();
        let repos_dir = test_dir.path().join("repos");
        let test_workspace =
            Workspace::new(test_dir.path().join("workspace").as_path(), "test_fetch");
        test_workspace.init_if_missing(false).unwrap();
        let address = spawn_test_server(repos_dir.as_path(), &[test_repo.clone()])
            .await
            .unwrap();
        let fetch = Fetch {
            git_repo: &test_workspace,
            target_url: &test_repo.address(&address),
            use_git_binary: Some(false),
            git_config_path: git_config_path.as_path(),
            ref_names: None,
        };
        fetch.fetch().await.unwrap();
        let repository = Repository::open_bare(test_workspace.repository_path()).unwrap();
        let mut walk = repository.revwalk().unwrap();
        walk.push_head().unwrap();
        let last_commit_id = walk.next().unwrap().unwrap();
        let last_commit = repository.find_commit(last_commit_id).unwrap();
        let last_commit_message = last_commit.message().unwrap();
        assert!(last_commit_message == "Test Commit: 1/1")
    }
}
