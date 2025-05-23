use std::path::Path;

use tokio::process::Command;
use url::Url;

use crate::execute::CommandBuilder;

/// Find the default branch of a git repository
pub struct GetHead<'a> {
    /// The url of the target repository
    pub url: &'a Url,
    /// Path to Lorry's git config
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
    use url::Url;

    use crate::{
        remote::Remote,
        test_server::{spawn_test_server, TestBuilder, DEFAULT_WORKSPACE},
    };

    #[tokio::test]
    async fn test_get_head_binary() {
        let test = TestBuilder::default()
            .test_repo("hello.git")
            .workspace(DEFAULT_WORKSPACE)
            .git_config();
        let repos_dir = test.dir.join("repos");
        let addr = spawn_test_server(&repos_dir, &[test.test_repo.unwrap()])
            .await
            .unwrap();
        let url = Url::parse(&format!("http://lorry:insecure@{}/hello.git", addr)).unwrap();
        Remote {
            workspace: &test.workspace.unwrap(),
            use_git_binary: Some(true),
            git_config_path: &test.git_config.unwrap(),
        }
        .set_head(&url)
        .await
        .unwrap();
    }
}
