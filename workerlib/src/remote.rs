use std::path::Path;

use git2::{Direction, Error as GitError, Repository};
use url::Url;

use crate::{
    execute::{execute, Error as ExecutionError},
    get_head::GetHead,
    git_config::DEFAULT_GIT_BRANCH,
    ls_remote::LsRemote,
    workspace::Workspace,
};

/// An error occurred during a remote connection to the upstream repository
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Error fetching with the Git binary: {0}")]
    Command(#[from] ExecutionError),

    #[error("Error fetching with Libgit2: {0}")]
    Git(#[from] GitError),
}
/// Refname as returned by the remote
#[derive(Clone, PartialEq, Eq)]
pub struct Ref(pub String);

impl Ref {
    // return a refspec style remote for the git command
    pub fn git_ref_spec(&self) -> String {
        format!("+{}:{}", self.0, self.0)
    }
}

impl From<Ref> for String {
    fn from(val: Ref) -> Self {
        val.0.to_string()
    }
}

impl From<&str> for Ref {
    fn from(value: &str) -> Self {
        Ref(value.to_string())
    }
}

/// All refs as returned by the remote server
pub struct RemoteRefs(pub Vec<Ref>);

/// Interact with a remote git repository using either git binary or libgit2.
pub struct Remote<'a> {
    pub workspace: &'a Workspace,
    pub use_git_binary: Option<bool>,
    pub git_config_path: &'a Path,
}

impl Remote<'_> {
    async fn list_with_binary(&self, remote: &Url) -> Result<RemoteRefs, Error> {
        let (stdout, _) = execute(
            &LsRemote {
                url: remote,
                config_path: self.git_config_path,
            },
            &self.workspace.repository_path(),
        )
        .await?;
        Ok(LsRemote::parse_output(&stdout))
    }

    async fn list_with_git2(&self, remote: &Url) -> Result<RemoteRefs, Error> {
        let repository_path = self.workspace.repository_path();
        let remote = remote.to_string();
        let heads = tokio::task::spawn_blocking(move || {
            let repository = Repository::open_bare(repository_path.as_path())?;
            let mut remote = repository.remote_anonymous(&remote)?;
            remote.connect(Direction::Fetch)?;
            let heads = remote
                .list()?
                .iter()
                .filter_map(|remote| {
                    let name = remote.name();
                    // ignore "peeled" remote refs
                    if name.ends_with("^{}") {
                        return None;
                    };
                    // various forges create their own refs such as gitlab
                    // which adds refs/merge-requests/<ID>/.. to a repository's
                    // refs. We don't want these exposed and we're only using
                    // defacto refs/heads | refs/tags. NOTE that it is possible
                    // some remotes use something different that we may want to
                    // support in the future.
                    if name.starts_with("refs/heads") || name.starts_with("refs/tags") {
                        Some(Ref(name.to_string()))
                    } else {
                        None
                    }
                })
                .collect();
            Ok::<Vec<Ref>, git2::Error>(heads)
        })
        .await;
        let heads = heads.unwrap()?;
        Ok(RemoteRefs(heads))
    }

    /// List refs as returned by the remote server
    pub async fn list(&self, remote: &Url) -> Result<RemoteRefs, Error> {
        // NOTE: Some self-hosted git servers do not support libgit2
        // and will not connect without a git binary.
        // Internal git failure: early EOF; class=Net (12); code=Eof (-20)
        let refs = if self
            .use_git_binary
            .is_some_and(|use_git_binary| use_git_binary)
        {
            self.list_with_binary(remote).await?
        } else {
            self.list_with_git2(remote).await?
        };
        Ok(refs)
    }

    async fn set_head_with_binary(&self, remote: &Url) -> Result<(), Error> {
        let repository_path = self.workspace.repository_path();
        let (stdout, _) = execute(
            &GetHead {
                url: remote,
                config_path: self.git_config_path,
            },
            &repository_path,
        )
        .await?;
        // Uses git2 for opening repository on disk
        let head = GetHead::parse_output(&stdout)
            .await
            .unwrap_or(DEFAULT_GIT_BRANCH.to_string());
        Repository::open_bare(repository_path.as_path()).and_then(|repo| repo.set_head(&head))?;
        Ok(())
    }

    async fn set_head_with_git2(&self, remote: &Url) -> Result<(), Error> {
        let repository_path = self.workspace.repository_path();
        let remote = remote.to_string();
        let branch = tokio::task::spawn_blocking(move || {
            let repository = Repository::open_bare(repository_path.as_path())?;
            let mut remote = repository.remote_anonymous(&remote)?;
            remote.connect(Direction::Fetch)?;
            match remote
                .default_branch()
                .and_then(|head| repository.set_head(head.as_str().unwrap_or(DEFAULT_GIT_BRANCH)))
            {
                Ok(_) => tracing::debug!(
                    "Successfully set default branch on workspace: {:?}",
                    repository_path
                ),
                Err(e) => tracing::warn!(
                    "Failed to set default branch on workspace: {:?}, Err: {}",
                    repository_path,
                    e
                ),
            }
            remote.disconnect()?;
            Ok::<(), git2::Error>(())
        })
        .await;
        // handle JoinError
        branch.unwrap()?;
        Ok(())
    }

    /// Set the default branch of a workspace to match upstream.
    pub async fn set_head(&self, remote: &Url) -> Result<(), Error> {
        if self
            .use_git_binary
            .is_some_and(|use_git_binary| use_git_binary)
        {
            self.set_head_with_binary(remote).await?;
        } else {
            self.set_head_with_git2(remote).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod test {

    use super::*;

    use crate::git_config::Config;
    use crate::test_server::{spawn_test_server, TestRepo, EXAMPLE_COMMIT};
    use crate::workspace::Workspace;
    use tempfile::tempdir;
    use tokio::fs::File;
    use tokio::io::AsyncWriteExt;
    use url::Url;

    #[tokio::test]
    async fn remote_list() {
        let test_repo = TestRepo((String::from("hello.git"), vec![EXAMPLE_COMMIT.to_string()]));
        let test_dir = tempdir().unwrap();
        let repos_dir = test_dir.path().join("repos");
        let addr = spawn_test_server(&repos_dir, &[test_repo]).await.unwrap();
        let workspace = Workspace(test_dir.path().join("workspace"));
        workspace.init_if_missing(false, true).unwrap();
        let url = Url::parse(&format!("http://lorry:insecure@{}/hello.git", addr)).unwrap();
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup(
                "hello@example.org",
                1,
                false,
                Some("HTTP/1.1"),
                Path::new("/dev/null"),
                None,
            )
            .unwrap();
        let refs = Remote {
            workspace: &workspace,
            use_git_binary: Some(false),
            git_config_path: &git_config_path,
        }
        .list(&url)
        .await
        .unwrap();
        assert!(refs.0.iter().any(|r| r.0 == "refs/heads/main"));
    }

    #[tokio::test]
    async fn test_set_head() {
        let test_repo = TestRepo((String::from("test-head.git"), vec![]));
        let test_dir = tempdir().unwrap();
        let repos_dir = test_dir.path().join("repos");
        let addr = spawn_test_server(&repos_dir, &[test_repo]).await.unwrap();
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup(
                "hello@example.org",
                1,
                false,
                Some("HTTP/1.1"),
                Path::new("/dev/null"),
                None,
            )
            .unwrap();
        let workspace = Workspace(test_dir.path().join("workspace"));
        workspace.init_if_missing(false, true).unwrap();
        // Mock a git push from upstream refs/heads/main
        let mut file = File::create_new(
            workspace
                .repository_path()
                .join(format!("refs/heads/{}", DEFAULT_GIT_BRANCH)),
        )
        .await
        .unwrap();
        // Write an arbitrary commit SHA so ref does not appear corrupted
        file.write_all(b"c72c3cc226d697501377abaca6f6a41fb6762335")
            .await
            .unwrap();
        file.flush().await.unwrap();
        let url = Url::parse(&format!("http://lorry:insecure@{}/test-head.git", addr)).unwrap();
        let remote = Remote {
            workspace: &workspace,
            use_git_binary: Some(false),
            git_config_path: &git_config_path,
        };
        // Set the default branch/symbolic ref HEAD
        remote.set_head(&url).await.unwrap();
        assert_eq!(workspace.head().unwrap(), "refs/heads/main")
    }
}
