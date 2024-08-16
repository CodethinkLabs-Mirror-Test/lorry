use std::io::Error as IoError;
use std::path::Path;

/// Arguments used across all worker operations
mod arguments;

/// Module used to download raw files from the internet and mirror them into
/// a working directory.
mod download;

/// Fetch git sources into a workspace
mod fetch;

///Representation of `.lorry` specification files
pub mod lorry_specs;

/// Responsible for importing files into the file system for LFS backed mirrors
mod importer;

/// Wrapper for running low level git commands and initializing the underlying
/// mirror cache directory on a per-mirror basis
pub mod workspace;

/// Configure the global settings of all git-binary based operations.
pub mod git_config;

/// Execute internal commands
pub mod execute;

/// Helper wrapper for mirroring arbitrary raw files into an LFS backed remote
/// downstream repository.
mod raw_files;

/// Internal server for various integration tests
#[cfg(test)]
mod test_server;

use crate::execute::{execute, Command, CommandBuilder, Error as ExecutionError};
pub use arguments::Arguments;
pub use lorry_specs::extract_lorry_specs;
pub use lorry_specs::LorrySpec;

use git2::{Error as Libgit2Error, Repository};
use glob::Pattern;
use lorry_specs::SingleLorry;
use thiserror::Error;
use url::Url;

pub const DEFAULT_BRANCH_NAME: &str = "main";
pub const DEFAULT_REF_NAME: &str = "refs/heads/main";

#[derive(
    Copy, Clone, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum, Debug, serde::Deserialize,
)]
pub enum WhenToOperate {
    #[serde(rename = "first")]
    First,

    #[serde(rename = "never")]
    Never,

    #[serde(rename = "always")]
    Always,
}

/// Top-level error type containing all possible errors during a mirroring operation.
#[derive(Error, Debug)]
pub enum Error {
    /// The upstream was a git repo. There was an error pulling from the remote.
    #[error("Failed to fetch upstream: {0}")]
    Fetch(#[from] fetch::Error),

    /// Indicates that the job exceeded the time it was allocated in the
    /// lorry configuration
    #[error("job exceeded the allocated timeout: {seconds}")]
    TimeoutExceeded { seconds: u64 },

    /// An error occurred that originated in the workspace module.
    #[error("Workspace Error: {0}")]
    WorkspaceError(#[from] workspace::Error),

    /// An error occured when importing raw files into a working directory.
    #[error("LFS Importer Error: {0}")]
    LFSImporter(#[from] importer::Error),

    /// Generic command execution error not specific to any particular module.
    #[error("Command Execution Error: {0}")]
    Command(#[from] ExecutionError),

    /// Generic IO error
    #[error("IO Error: {0}")]
    Io(#[from] IoError),

    /// Tried to access a repository on the local filesystem as the downstream,
    /// but the given path is not a valid one.
    #[error(
        "Downstream is specified as a path on the local filesystem, but the path is malformed."
    )]
    InvalidPath(String),

    /// Problem parsing a downstream git url
    #[error("Failed to construct path to downstream git repo")]
    ParseError(#[from] url::ParseError),

    /// Generic Libgit2 failure not specific to any particular module.
    #[error("Internal git failure")]
    Libgit2Error(#[from] Libgit2Error),

    /// Indicates that 100% of the desired refs failed to push to the
    /// downstream.
    #[error("All refspecs failed")]
    AllRefspecsFailed { message: String, n_attempted: i64 },

    /// Indicates a refspec was malformed
    #[error("Invalid Refspec")]
    InvalidRefspec { pattern: String, error: String },

    /// An error related to raw-file management occurred.
    #[error("Raw File Related Error: {0}")]
    RawFiles(#[from] raw_files::Error),

    /// Indicates none of the refs in the mirror configuration matches those
    /// that were available in the repository.
    #[error("No Matching Refspecs")]
    NoMatchingRefspecs,
}

impl Error {
    /// return the underlying status code from the error if the error is the
    /// result of an command execution failure otherwise return nothing.
    #[allow(clippy::collapsible_match)]
    pub fn status(&self) -> Option<i32> {
        match self {
            Error::Fetch(e) => match e {
                fetch::Error::Command(e) => e.status(),
                _ => None,
            },
            Error::Command(e) => match e {
                ExecutionError::IO {
                    command: _,
                    source: _,
                } => None,
                ExecutionError::CommandError {
                    command: _,
                    status,
                    stderr: _,
                } => Some(status.code().unwrap_or(-1)),
            },
            _ => None,
        }
    }
}

/// Push the contents of a mirror directory into the downstream
struct Push<'a> {
    pub url: &'a url::Url,
    // ref that should be pushed
    pub ref_name: &'a str,
    // path to the global git configuration file
    pub config_path: &'a Path,
}

impl CommandBuilder for Push<'_> {
    fn build(&self, current_dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(current_dir);
        cmd.envs([(
            crate::git_config::GIT_CONFIG_GLOBAL,
            self.config_path.to_string_lossy().as_ref(),
        )]);
        cmd.args(["--bare", "push", self.url.as_str(), self.ref_name]);
        cmd
    }
}

/// Push a git based mirror to the downstream server
/// TODO: Add option to use libgit2 for push in addition to pull on git mirrors.
async fn push_to_mirror_server(
    lorry_spec: &SingleLorry,
    lorry_name: &str,
    url_to_push_to: &Url,
    active_repo: &workspace::Workspace,
    arguments: &arguments::Arguments,
) -> Result<(), Error> {
    if url_to_push_to.scheme() == "file" {
        let url_to_push_to = url_to_push_to
            .to_file_path()
            .map_err(|_| Error::InvalidPath(url_to_push_to.to_string()))?;
        //this repo is bieng pushed to the local filesystem
        //make sure it exists first
        if !url_to_push_to.exists() {
            // TODO: support non-gitlab
            tracing::info!("Creating local repository: {:?}", url_to_push_to);
            unimplemented!("cannot support local mirror pushing yet");
        }
    }

    let mut glob_patterns: Vec<Pattern> = Vec::new();

    tracing::debug!("Pushing {} to mirror at {:?}", lorry_name, &url_to_push_to);

    if let Some(patterns) = &lorry_spec.refspecs {
        for pattern in patterns {
            tracing::debug!("compiling glob pattern: {}", pattern);
            let glob_pattern = Pattern::new(pattern).map_err(|e| {
                tracing::warn!("lorry spec contains an invalid pattern: {}", e.to_string());
                Error::InvalidRefspec {
                    pattern: pattern.to_string(),
                    error: e.to_string(),
                }
            })?;
            glob_patterns.push(glob_pattern);
        }
    }

    let mut refs: Vec<String> = Vec::new();
    let repository = Repository::open(active_repo.repository_path())?;

    // keep track of any refs that fail to push
    let mut rejected_refs: Vec<String> = Vec::new();

    for ref_name in repository.references()? {
        let ref_name = ref_name?;
        let name = ref_name.name().unwrap();
        if !glob_patterns.is_empty() {
            'inner: for pattern in glob_patterns.clone() {
                tracing::debug!("comparing {} {}", pattern.as_str(), name);
                if pattern.matches(name) {
                    tracing::debug!("pattern {} matches {}", pattern.as_str(), name);
                    refs.push(name.to_string());
                    break 'inner;
                }
            }
            tracing::debug!("skipping ref since it has no matches: {}", name);
        } else {
            // match all refs if none are specified
            refs.push(name.to_string());
        }
    }

    tracing::info!("pushing {} refs", refs.len());

    // walk through each reference and attempt to push them up one by one, if
    // a reference fails append it's name to the rejected_refs array.

    let mut n_succeeded = 0;
    let n_attempted = refs.len() as i64;

    if n_attempted == 0 {
        return Err(Error::NoMatchingRefspecs);
    }

    for ref_name in refs {
        let remote_url = url_to_push_to.to_string();
        tracing::debug!(
            "Using git binary to push remote: {}",
            utils::redact::redact(&remote_url)
        );

        let result = execute(
            &Push {
                url: url_to_push_to,
                ref_name: &ref_name,
                config_path: arguments.git_config_path.as_path(),
            },
            active_repo.repository_path().as_path(),
        )
        .await;

        if let Some(err) = result.err() {
            tracing::warn!("push failed: {}", err);
            rejected_refs.push(ref_name);
        } else {
            n_succeeded += 1;
        }
    }

    if !rejected_refs.is_empty() {
        tracing::warn!(
            "{}/{} references have failed: {:?}",
            rejected_refs.len(),
            n_attempted,
            rejected_refs
        );
    };

    tracing::info!("{} references have succeeded", n_succeeded);

    if n_succeeded == 0 {
        return Err(Error::AllRefspecsFailed {
            message: String::from("all references failed to push to downstream remote"),
            n_attempted,
        });
    }

    // TODO: Implement a "degraded" status where the mirror has not completely
    // failed but has encountered some errors when pushing refs.

    Ok(())
}

/// Attempt to mirror a repository from an upstream host into the configured
/// downstream server. NOTE: The only supported downstream configuration is
/// currently Gitlab.
///
/// Rough outline of the order of operations is:
///
/// 1. Attempt to fetch repository data from the downstream into the working
/// directory of the local mirror.
///
/// 2. Fetch the upstream repository on top of the working directory of the
/// local mirror applying new updates.
///
/// 3. Push the local mirror back into the downstream updating it with new
/// refs.
///
/// Fetching the downstream repository initially ensures that Lorry can work
/// in a stateless environment and will consider the downstream mirror the
/// source of truth.
///
/// This workflow applies to both LFS and normal Git mirrors. In the case of
/// LFS the raw files are also downloaded into the working directory prior to
/// running download operations.
///
/// In the event that the downstream repository becomes corrupted in someway
/// the procedure is to delete and reinitialize an empty repository in which
/// case the upstream mirror will be re-imported from scratch.
///
/// TODO: This code can be factored out better
pub async fn try_mirror(
    lorry_details: &LorrySpec,
    lorry_name: &str,
    downstream_url: &url::Url,
    workspace: &workspace::Workspace,
    arguments: &Arguments,
) -> Result<(), Error> {
    match lorry_details {
        LorrySpec::Git(single_lorry) => {
            tracing::info!("Ensuring local mirror is consistent with downstream");
            crate::fetch::Fetch {
                git_repo: workspace,
                target_url: downstream_url,
                use_git_binary: arguments.use_git_binary,
                git_config_path: arguments.git_config_path.as_path(),
            }
            .fetch()
            .await?;
            tracing::info!("Fetching upstream repository into local mirror");
            crate::fetch::Fetch {
                git_repo: workspace,
                target_url: &url::Url::parse(single_lorry.url.as_str()).unwrap(), // FIXME
                use_git_binary: arguments.use_git_binary,
                git_config_path: arguments.git_config_path.as_path(),
            }
            .fetch()
            .await?;

            push_to_mirror_server(
                single_lorry,
                lorry_name,
                downstream_url,
                workspace,
                arguments,
            )
            .await?;
        }
        LorrySpec::RawFiles(raw_files) => {
            tracing::info!("Fetching raw files from downstream to ensure consistency");
            let mut lfs_url = downstream_url.clone();
            lfs_url.set_path(&format!("{}/info/lfs", lfs_url.path()));
            let fetch_err = execute(
                &raw_files::FetchDownstreamRawFiles {
                    url: downstream_url,
                    lfs_url: &lfs_url,
                    worktree: workspace.lfs_data_path().as_path(),
                    config_path: arguments.git_config_path.as_path(),
                },
                &workspace.repository_path(),
            )
            .await;
            // TODO: I would prefer to explicitly detect if the repository
            // exists or not but the code calling the Gitlab API needs work.
            // BUG: Be aware that if the downstream fails for some other reason
            // like the server being down that this will create a new
            // repository and push it's contents up causing a rejection error.
            // If this happens then you need to manually delete the mirror
            // directory and on the next run it will properly import the
            // downstream sources.
            if let Err(err) = fetch_err {
                tracing::warn!("Fetch failed but might not be an error: {}", err);
            } else {
                tracing::info!("Local mirror is consistent with downstream");
            }
            let importer = importer::Importer(raw_files.clone());
            let helper = raw_files::Helper(workspace.clone());
            // initialize the LFS repository if it hasn't been already creating
            // the first commit which enables tracking of everything within.
            helper
                .initial_commit_if_missing(arguments.git_config_path.as_path())
                .await?;
            // download any new raw files
            let modified = importer
                .ensure(&workspace.lfs_data_path(), arguments)
                .await?;
            if modified {
                // import new data that was just downloaded
                helper
                    .import_data(arguments.git_config_path.as_path())
                    .await?;
            } else {
                tracing::info!("No new files were added or removed, nothing to do")
            };

            tracing::info!("Synchronizing local raw-file mirror to downstream");
            let mut lfs_url = downstream_url.clone();
            lfs_url.set_path(&format!("{}/info/lfs", lfs_url.path()));
            execute(
                &raw_files::PushRawFiles {
                    url: downstream_url,
                    lfs_url: &lfs_url,
                    worktree: workspace.lfs_data_path().as_path(),
                    config_path: arguments.git_config_path.as_path(),
                },
                workspace.repository_path().as_path(),
            )
            .await?;
        }

        LorrySpec::Tarball(_) => unimplemented!("This will be removed soon"),
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    use git2::Repository;
    use tempfile::tempdir;

    use crate::git_config::Config;
    use crate::test_server::{spawn_test_server, TestRepo, EXAMPLE_COMMIT_1};
    use crate::workspace::Workspace;

    #[tokio::test]
    async fn test_try_mirror() {
        let upstream_repo = TestRepo((
            String::from("hello.git"),
            vec![EXAMPLE_COMMIT_1.to_string()],
        ));
        let downstream_repo = TestRepo((String::from("hello.git"), vec![]));
        let test_dir = tempdir().unwrap();
        let mirror_workspace_dir = test_dir.path().join("workspace");
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = Config(git_config_path.to_path_buf());
        git_config
            .setup("hello@example.org", 1, false, Path::new("/dev/null"))
            .unwrap();
        let repos_upstream_dir = test_dir.path().join("repos_upstream");
        let repos_downstream_dir = test_dir.path().join("repos_downstream");
        let test_workspace =
            Workspace::new(test_dir.path().join("workspace").as_path(), "test_fetch");
        test_workspace.init_if_missing(false).unwrap();
        // Upstream server
        let upstream_address =
            spawn_test_server(repos_upstream_dir.as_path(), &[upstream_repo.clone()])
                .await
                .unwrap();
        // Downstream server
        let downstream_address =
            spawn_test_server(repos_downstream_dir.as_path(), &[downstream_repo.clone()])
                .await
                .unwrap();

        let workspace = Workspace::new(mirror_workspace_dir.as_path(), "test-repo");
        workspace.init_if_missing(false).unwrap();

        try_mirror(
            &LorrySpec::Git(SingleLorry {
                url: upstream_repo.address(&upstream_address).to_string(),
                refspecs: None,
                check_ssl_certificates: false,
                lfs: None,
                gc: None,
            }),
            "test_lorry",
            &downstream_repo.address(&downstream_address),
            &workspace,
            &Arguments {
                working_area: test_dir.path().to_path_buf(),
                use_git_binary: Some(true),
                git_config_path,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // ensure that downstream contains the git from the upstream
        let repository = Repository::open_bare(repos_downstream_dir.join("hello.git")).unwrap();
        let mut walk = repository.revwalk().unwrap();
        walk.push_head().unwrap();
        let last_commit_id = walk.next().unwrap().unwrap();
        let last_commit = repository.find_commit(last_commit_id).unwrap();
        let last_commit_message = last_commit.message().unwrap();
        assert!(last_commit_message == "Test Commit: 1/1")
    }
}
