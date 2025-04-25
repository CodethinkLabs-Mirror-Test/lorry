use std::path::Path;

use tokio::process::Command;

use crate::{execute::CommandBuilder, remote::RemoteRefs};

/// Use git binary to list the references on a remote with `git ls-remote`.
pub struct LsRemote<'a> {
    // Path to target
    pub url: &'a url::Url,

    // Path to the global git configuration file
    pub config_path: &'a Path,
}

impl LsRemote<'_> {
    /// Parse the output of the git binary for `ls-remote`.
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
    async fn test_remote_list_binary() {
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
            use_git_binary: Some(true),
            git_config_path: &git_config_path,
        }
        .list(&url)
        .await
        .unwrap();
        assert!(refs.0.iter().any(|r| r.0 == "refs/heads/main"));
    }
}
