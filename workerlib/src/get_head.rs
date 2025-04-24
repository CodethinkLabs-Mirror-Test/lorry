use std::path::Path;

use tokio::process::Command;
use url::Url;

use crate::execute::CommandBuilder;

/// Use git binary to find the default branch of a git repository.
/// uses `git remote show`.
pub struct GetHead<'a> {
    pub url: &'a Url,
    pub config_path: &'a Path,
}

impl GetHead<'_> {
    /// Parse the output of `git remote show` for the default branch,
    /// returning None if the default branch cannot be resolved.
    pub async fn parse_output(output: &str) -> Option<String> {
        output.lines().find_map(|line| {
            line.trim()
                .strip_prefix("HEAD branch: ")
                .map(|head| format!("refs/heads/{}", head))
        })
    }
}

impl CommandBuilder for GetHead<'_> {
    fn build(&self, current_dir: &Path) -> Command {
        let args = vec!["remote", "show", self.url.as_str()];
        tracing::debug!("Invoking git command with args: {:?}", args);
        let mut cmd = Command::new("git");
        cmd.current_dir(current_dir);
        cmd.envs([(
            crate::git_config::GIT_CONFIG_GLOBAL,
            self.config_path.to_string_lossy().as_ref(),
        )]);
        cmd.args(args);
        cmd
    }
}

#[cfg(test)]
mod test {
    use std::path::Path;

    use tempfile::tempdir;
    use url::Url;

    use crate::{
        git_config::Config,
        remote::Remote,
        test_server::{spawn_test_server, TestRepo, EXAMPLE_COMMIT},
        workspace::Workspace,
    };

    #[tokio::test]
    async fn test_get_head_binary() {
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
        Remote {
            workspace: &workspace,
            use_git_binary: Some(true),
            git_config_path: &git_config_path,
        }
        .set_head(&url)
        .await
        .unwrap();
    }
}
