use std::{io::Write, path::PathBuf};

use crate::{comms, upstream};

#[derive(Clone, Debug)]
pub struct LocalDownstream {
    pub base_dir: PathBuf,
}

/// This is only used for testing purposes, and should not be used by real users
/// This is prevented by having `clap` skip the command that would go down this codepath, so it should be inaccessible
impl LocalDownstream {
    pub(crate) async fn prepare_repo(
        &self,
        repo_path: &comms::LorryPath,
        metadata: upstream::UpstreamRepoMetadata,
    ) -> Result<(), Box<dyn std::error::Error + Send>> {
        let debug = |s: String| async move { tracing::debug!(s) };

        let repo_path = self.base_dir.join(format!("{}.git", repo_path));

        std::fs::create_dir_all(&repo_path)
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;

        let cwd = std::env::current_dir()
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;
        utils::command_wrapper::CommandBuilder::new("git")
            //TODO this code is not ideal: (see how if metadate.head is None then we create the repo with the default branch but then only call git-dir if it was set...), I have a feeling in practice head should never be None and it's just defensive programming on the part of the old version; we can ascertain this when we implement concrete upstreams.
            .args(&[
                "init",
                "--bare",
                "-b",
                metadata
                    .head
                    .as_deref()
                    .unwrap_or(workerlib::DEFAULT_BRANCH_NAME),
            ]) //TODO The original also passes in tempates, but they're empty in the repo so I'm just ignoreign them for now becuase I assume they do nothing
            .arg(&repo_path)
            .execute(&cwd, debug)
            .await
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;

        if let Some(head) = metadata.head {
            utils::command_wrapper::CommandBuilder::new("git")
                .arg("--git-dir")
                .arg(&repo_path)
                .args(&["symbolic-ref", "HEAD"])
                .arg(format!("refs/heads/{}", head))
                .execute(&cwd, debug)
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;
        }

        if let Some(description) = metadata.description {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .open(repo_path.join("description"))
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;

            f.write_all(description.as_bytes())
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;
        }

        Ok(())
    }
}

//TODO we're starting to run into a lot of super::super::s, try to restructre to make the paths more sane...
