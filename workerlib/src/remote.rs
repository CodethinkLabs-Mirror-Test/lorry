use git2::{Direction, Repository};
use url::Url;

use crate::{git_config::DEFAULT_GIT_BRANCH, workspace::Workspace};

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

/// Interact with a remote git repository
pub struct Remote<'a>(pub &'a Workspace);

impl Remote<'_> {
    // TODO: add a function which opens a connection to the remote so that
    // these functions can be run on the same open connection instance.

    /// List refs as returned by the remote server
    pub async fn list(&self, remote: &Url) -> Result<RemoteRefs, git2::Error> {
        let repository_path = self.0.repository_path();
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

    /// Set the default branch of a workspace to match upstream.
    pub async fn set_head(&self, remote: &Url) -> Result<(), git2::Error> {
        let repository_path = self.0.repository_path();
        let remote = remote.to_string();
        let _ = tokio::task::spawn_blocking(move || {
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
        Ok(())
    }
}

#[cfg(test)]
mod test {

    use super::*;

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
        let refs = Remote(&workspace).list(&url).await.unwrap();
        assert!(refs.0.iter().any(|r| r.0 == "refs/heads/main"));
    }

    #[tokio::test]
    async fn test_set_head() {
        let test_repo = TestRepo((String::from("test-head.git"), vec![]));
        let test_dir = tempdir().unwrap();
        let repos_dir = test_dir.path().join("repos");
        let addr = spawn_test_server(&repos_dir, &[test_repo]).await.unwrap();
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
        let remote = Remote(&workspace);
        // Set the default branch/symbolic ref HEAD
        remote.set_head(&url).await.unwrap();
        assert_eq!(workspace.head().unwrap(), "refs/heads/main")
    }
}
