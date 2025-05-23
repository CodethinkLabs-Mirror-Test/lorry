//!
//! Git binary for listing refs on a remote
//!

use std::path::Path;

use tokio::process::Command;

use crate::{execute::CommandBuilder, remote::RemoteRefs};

/// List refs on a remote with `git ls-remote`.
pub struct LsRemote<'a> {
    // Path to target
    pub url: &'a url::Url,

    // Path to the global git configuration file
    pub config_path: &'a Path,
}

impl LsRemote<'_> {
    /// Parse the output of the git binary for `ls-remote`.
    #[tracing::instrument(name = "ls_remote::parse_output", skip_all)]
    pub fn parse_output(output: &str) -> RemoteRefs {
        tracing::debug!("Parsing output {}", output);
        output.lines().fold(RemoteRefs(vec![]), |mut accm, line| {
            if line.ends_with("^{}") {
                return accm;
            }
            if let Some((_, refs)) = line.split_once("\t") {
                if refs.starts_with("refs/heads") || refs.starts_with("refs/tags") {
                    accm.0.push(refs.into());
                }
            }
            accm
        })
    }
}

impl CommandBuilder for LsRemote<'_> {
    fn build(&self, current_dir: &Path) -> Command {
        let args = vec!["ls-remote", self.url.as_str()];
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
    async fn test_remote_list_binary() {
        let test = TestBuilder::default()
            .test_repo("hello.git")
            .workspace(DEFAULT_WORKSPACE)
            .git_config();
        let repos_dir = test.dir.join("repos");
        let addr = spawn_test_server(&repos_dir, &[test.test_repo.unwrap()])
            .await
            .unwrap();
        let url = Url::parse(&format!("http://lorry:insecure@{}/hello.git", addr)).unwrap();
        let refs = Remote {
            workspace: &test.workspace.unwrap(),
            use_git_binary: Some(true),
            git_config_path: &test.git_config.unwrap(),
        }
        .list(&url)
        .await
        .unwrap();
        assert!(refs.0.iter().any(|r| r.0 == "refs/heads/main"));
    }
}
