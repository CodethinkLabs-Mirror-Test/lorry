//TODO perhaps change all uses of paths to the relative_path crate? It's supposed to be more cross-platform, at the very least
use lorry_specs::GCOptions;
use std::io::Error as IoError;
use std::path::Path;
use std::path::PathBuf;
use tracing::Level;

mod download;

/// Fetch git sources into a workspace
mod fetch;

///Representation of `.lorry` specification files
pub mod lorry_specs;

/// Responsible for importing files into the file system for LFS backed mirrors
mod importer;

pub mod workspace;

/// The various errors that can be thrown during a mirroring operation
pub mod errors;

pub mod git_config;

/// all git commands used across the library
pub mod git_commands;

use futures::TryFutureExt;

use git2::{Error as Libgit2Error, Repository};
use glob::Pattern;
use lorry_specs::SingleLorry;
use thiserror::Error;
use url::Url;
use utils::command_wrapper::{CommandBuilder, CommandExecutionError};

// use a_b_switching::InternalGitDirectory;
pub use lorry_specs::extract_lorry_specs;
pub use lorry_specs::LorrySpec;

use crate::fetch::GitMirrorError;

pub const DEFAULT_BRANCH_NAME: &str = "main";
pub const DEFAULT_REF_NAME: &str = "refs/heads/main";

/// Options specifying how to carry out the mirroring operation
#[derive(Debug, Clone)]
pub struct Arguments {
    /// Directory for holding intermediate git repos and other internal data
    pub working_area: PathBuf,

    /// only mirror from upstreams, do not push to downstream mirror server
    pub pull_only: bool,

    /// Report debugging information to STDOUT
    pub verbose_logging: bool,

    /// Repack git repos when an import has been updated.
    pub repack: bool,

    /// The repack window size
    pub repack_window_size: String,

    /// Keep multiple timestamped backups
    pub keep_multiple_backups: bool,

    /// Options for to pass to `git push` when pushing to the downstream server.
    pub push_options: Vec<String>,

    /// Validate SSL/TLS server certifications. Some upstreams may not have set thiers up correctly so we should disable this if we trust them until they fix thier certificates.
    pub check_ssl_certificates: bool,

    ///  The maximum number of redirections that should be followed by the client
    pub maximum_redirects: u32,

    /// Log Level
    pub log_level: Option<Level>,

    pub use_git_binary: Option<bool>,
    pub pack_threads: Option<usize>,

    pub git_config_path: PathBuf,
}

impl Default for Arguments {
    fn default() -> Self {
        Self {
            working_area: PathBuf::from("workd"),
            pull_only: false,
            verbose_logging: false,
            repack: true,
            repack_window_size: "128M".to_string(),
            keep_multiple_backups: false,
            push_options: vec![],
            check_ssl_certificates: true,
            maximum_redirects: 0,
            log_level: Some(Level::INFO),
            use_git_binary: None,
            pack_threads: None,
            git_config_path: Path::new(git_config::DEFAULT_GIT_CONFIG_PATH).to_path_buf(),
        }
    }
}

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
#[non_exhaustive]
pub enum MirroringError {
    /// The upstream was a git repo. There was an error pulling from the remote.
    #[error("Failed to mirror git repo")]
    GitMirrorFailed(fetch::GitMirrorError),

    /// There was an error when pushing to the downstream mirror git repo.
    #[error("Failed to push to remote")]
    DownstreamPushFailed(PushToMirrorError),

    /// lorry was told to repack the git repository after carrying out the mirror, but this operation failed. It was not pushed.
    #[error("Could not repack the repo; it is potentially damaged")]
    CouldNotRepack {
        source: CommandExecutionError,
        repo: String,
    },

    /// There was a problem creating a directory to house the working area of this lorry.
    #[error("Could create the dir corresponding to the working area for the given repository")]
    CouldNotCreateWorkingArea {
        source: std::io::Error,
        path: PathBuf,
    },

    /// Indicates that the job exceeded the time it was allocated in the lorry configuration
    #[error("job exceeded the allocated timeout: {seconds}")]
    TimeoutExceeded { seconds: u64 },

    /// While ths parser can handle this type of lorry specification, the mirroring function does not support it (yet).
    #[error("This lorry type (probably tarball) cannot be handled by the executable.")]
    LorryTypeNotImplemented,

    /// An error occurred that originated in the workspace module
    #[error("Workspace Error: {0}")]
    WorkspaceError(#[from] workspace::Error),

    #[error("LFS Importer Error: {0}")]
    LFSImporter(#[from] importer::Error),

    #[error("Command Execution Error: {0}")]
    Command(#[from] CommandExecutionError),

    #[error("IO Error: {0}")]
    Io(#[from] IoError),
}

impl MirroringError {
    /// return the underlying status code from the error if the error is the
    /// result of an command execution failure otherwise return nothing.
    #[allow(clippy::collapsible_match)]
    pub fn status(&self) -> Option<i32> {
        match self {
            MirroringError::GitMirrorFailed(e) => match e {
                GitMirrorError::CouldNotFetch {
                    source,
                    upstream: _,
                } => source.status(),
                GitMirrorError::Command(e) => e.status(),
                _ => None,
            },

            MirroringError::DownstreamPushFailed(e) => match e {
                PushToMirrorError::CouldNotInitializeRepo { source } => source.status(),
                PushToMirrorError::CouldNotPush { source } => source.status(),
                _ => None,
            },
            MirroringError::CouldNotRepack { source, repo: _ } => source.status(),
            MirroringError::CouldNotCreateWorkingArea { source: _, path: _ } => None,
            _ => None,
        }
    }
}

/// Error thrown if there is a problem updating the external downstream.
#[derive(Error, Debug)]
pub enum PushToMirrorError {
    /// The downstream mirror was specified as one on the local filesystem: however,  an error was encountered trying to create this repository.
    /// The result of the command used to create the repository are contained.
    #[error("Could not initialize mirror repo")]
    CouldNotInitializeRepo { source: CommandExecutionError },

    ///The `git push` to the downstream failed for some reason. The wrapped `CommandExecutionError` should contain the output of the push command,
    ///which can be examined for the originating error.
    #[error("Could not push to  mirror repo")]
    CouldNotPush { source: CommandExecutionError },

    ///Tried to access a repository on the local filesystem as the downstream, but the given path is not a valid one. The offending non-path is contained.
    #[error(
        "Downstream is specified as a path on the local filesystem, but the path is malformed."
    )]
    InvalidPath(String),

    #[error("Failed to construct path to downstream git repo")]
    ParseError(#[from] url::ParseError),

    #[error("Internal git failure")]
    Libgit2Error(#[from] Libgit2Error),

    #[error("All refspecs failed")]
    AllRefspecsFailed { message: String, n_attempted: i64 },

    #[error("Invalid Refspec")]
    InvalidRefspec { pattern: String, error: String },
}

/// LFS Helper useful for initializing and updating LFS repositories
struct LfsHelper(workspace::Workspace);

impl LfsHelper {
    async fn commit_all(&self, message: &str, git_config_path: &str) -> Result<(), MirroringError> {
        // All non-hidden files present in the work-tree of the repository are
        // added and committed.
        // NOTE: This can never be ran via libgit2 since we need git-lfs's
        // hooks which depend on the Git binary.
        CommandBuilder::new("git")
            .env(&[(crate::git_config::GIT_CONFIG_GLOBAL, git_config_path)])
            .args(&[
                "--bare",
                &format!("--work-tree={}", self.0.lfs_data_path().to_string_lossy()),
                "add",
                "--all",
            ])
            .execute(self.0.repository_path())
            .await?;
        CommandBuilder::new("git")
            .env(&[(crate::git_config::GIT_CONFIG_GLOBAL, git_config_path)])
            .args(&[
                "--bare",
                &format!("--work-tree={}", self.0.lfs_data_path().to_string_lossy()),
                "commit",
                &format!("--message={}", message),
            ])
            .execute(self.0.repository_path())
            .await?;
        Ok(())
    }

    pub async fn initial_commit(&self, git_config_path: &str) -> Result<(), MirroringError> {
        // if an LFS repository has no HEAD we assume it's because it has no
        // commits yet and we will initialize it with an LFS configuration that
        // tracks all files within
        if self.0.head().is_some() {
            tracing::debug!("LFS mirror is already active");
            return Ok(());
        }
        tracing::info!("Initializing LFS mirror for the first time");

        // write a gitattribute file that tracks everything except itself
        // within the repository.

        let git_attributes_content = r#"
*/** filter=lfs diff=lfs merge=lfs -text
.gitattributes  !filter !diff !merge text
"#;

        std::fs::write(
            self.0.lfs_data_path().join(".gitattributes"),
            git_attributes_content.as_bytes(),
        )?;

        self.commit_all("Lorry Initial Commit", git_config_path)
            .await?;
        Ok(())
    }

    pub async fn import_data(&self, git_config_path: &str) -> Result<(), MirroringError> {
        self.commit_all("Lorry Automated Commit", git_config_path)
            .await?;
        Ok(())
    }
}

///Once the upstream has been pulled in successfully, we can call this function to push the results up to our downstream
///takes the path of the new active repo to push, as well as the details of the lorry (to find the remote URL as well as push options).
/// TODO: Re-write this like Fetch
async fn push_to_mirror_server(
    lorry_details: &LorrySpec,
    lorry_name: &str,
    url_to_push_to: &Url,
    active_repo: &workspace::Workspace,
    arguments: &Arguments,
) -> Result<(), PushToMirrorError> {
    if url_to_push_to.scheme() == "file" {
        let url_to_push_to = url_to_push_to
            .to_file_path()
            .map_err(|_| PushToMirrorError::InvalidPath(url_to_push_to.to_string()))?;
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

    match lorry_details {
        LorrySpec::Git(git_spec) => {
            if let Some(patterns) = &git_spec.refspecs {
                for pattern in patterns {
                    tracing::debug!("compiling glob pattern: {}", pattern);
                    let glob_pattern = Pattern::new(pattern).map_err(|e| {
                        tracing::warn!("lorry spec contains an invalid pattern: {}", e.to_string());
                        PushToMirrorError::InvalidRefspec {
                            pattern: pattern.to_string(),
                            error: e.to_string(),
                        }
                    })?;
                    glob_patterns.push(glob_pattern);
                }
            }
        }
        LorrySpec::RawFiles(_) => {}
        LorrySpec::Tarball(_) => todo!(),
    }

    let mut refs: Vec<String> = Vec::new();
    let repository = Repository::open(active_repo.repository_path())?;

    // keep track of any refs that fail to push
    let mut rejected_refs: Vec<String> = Vec::new();

    'outer: for ref_name in repository.references()? {
        let ref_name = ref_name?;
        let name = ref_name.name().unwrap();
        if !glob_patterns.is_empty() {
            for pattern in glob_patterns.clone() {
                tracing::debug!("comparing {} {}", pattern.as_str(), name);
                if pattern.matches(name) {
                    tracing::debug!("pattern {} matches {}", pattern.as_str(), name);
                    refs.push(name.to_string());
                    break 'outer;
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

    for ref_name in refs {
        if !arguments.push_options.is_empty() {
            eprintln!("push_options are not supported and will be removed in a future version");
        }

        let remote_url = url_to_push_to.to_string();
        tracing::info!(
            "Using git binary to push remote: {}",
            utils::redact::redact(&remote_url)
        );

        let result = CommandBuilder::new("git")
            .arg("-c")
            .arg(format!(
                "pack.threads={}",
                arguments.pack_threads.unwrap_or(1)
            ))
            .arg("push")
            .arg("--tags")
            .arg(url_to_push_to.to_string())
            .arg(ref_name.clone())
            .execute(active_repo.repository_path())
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
            "{} references have failed: {:?}",
            rejected_refs.len(),
            rejected_refs
        );
    };

    tracing::info!("{} references have succeeded", n_succeeded);

    if n_succeeded == 0 {
        return Err(PushToMirrorError::AllRefspecsFailed {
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
) -> Result<(), MirroringError> {
    let default_gc_options = GCOptions {
        enabled: arguments.repack,
        window_size: Some(arguments.repack_window_size.clone()),
    };

    let gc_options = match lorry_details {
        LorrySpec::Git(lorry) => lorry.gc.as_ref().unwrap_or(&default_gc_options),
        LorrySpec::RawFiles(lorry) => lorry.gc.as_ref().unwrap_or(&default_gc_options),
        LorrySpec::Tarball(_) => unimplemented!(),
    };

    let needs_agressive: bool = match lorry_details {
        LorrySpec::Git(SingleLorry {
            url,
            check_ssl_certificates,
            refspecs: _,
            lfs,
            gc: _,
        }) => {
            tracing::info!("Ensuring local mirror is consistent with downstream");
            fetch::Fetch {
                git_repo: workspace,
                target_url: downstream_url.as_ref(),
                check_certificates: arguments.check_ssl_certificates && *check_ssl_certificates,
                lfs: *lfs,
                use_git_binary: arguments.use_git_binary,
                n_pack_threads: arguments.pack_threads,
                git_config_path: arguments.git_config_path.clone(),
            }
            .fetch()
            .await
            .map_err(MirroringError::GitMirrorFailed)?;

            tracing::info!("Fetching upstream  repository data to local mirror");
            fetch::Fetch {
                git_repo: workspace,
                target_url: url,
                check_certificates: arguments.check_ssl_certificates && *check_ssl_certificates,
                lfs: *lfs,
                use_git_binary: arguments.use_git_binary,
                n_pack_threads: arguments.pack_threads,
                git_config_path: arguments.git_config_path.clone(),
            }
            .fetch()
            .await
            .map_err(MirroringError::GitMirrorFailed)
            .map(|_| false)
        }

        LorrySpec::RawFiles(raw_files) => {
            tracing::info!("Ensuring local mirror is consistent with downstream");
            fetch::Fetch {
                git_repo: workspace,
                target_url: downstream_url.as_ref(),
                check_certificates: arguments.check_ssl_certificates
                    && raw_files.check_ssl_certificates,
                lfs: Some(true),
                use_git_binary: Some(true), // git binary is mandatory for LFS
                n_pack_threads: arguments.pack_threads,
                git_config_path: arguments.git_config_path.clone(),
            }
            .fetch()
            .await
            .map_err(MirroringError::GitMirrorFailed)
            .map(|_| false)?;
            let file_importer = importer::Importer(raw_files.clone());
            let helper = LfsHelper(workspace.clone());
            // initialize the LFS repository if it hasn't been already creating
            // the first commit which enables tracking of everything within.
            helper
                .initial_commit(&arguments.git_config_path.to_string_lossy())
                .await?;
            // download any new raw files
            let modified = file_importer
                .ensure(&workspace.lfs_data_path(), arguments)
                .await?;
            if modified {
                // import new data that was just downloaded
                helper
                    .import_data(&arguments.git_config_path.to_string_lossy())
                    .await?;
            } else {
                tracing::info!("No new files were imported, nothing to do")
            }
            Ok(false)
        }

        LorrySpec::Tarball(SingleLorry {
            url: _,
            check_ssl_certificates: _,
            refspecs: _,
            lfs: _,
            gc: _,
        }) => Err(MirroringError::LorryTypeNotImplemented),
    }?;

    if gc_options.enabled {
        tracing::info!("repacking git repository: {}", lorry_name);

        let final_window_size = gc_options
            .window_size
            .clone()
            .unwrap_or(arguments.repack_window_size.clone());
        tracing::debug!("window size is {}", final_window_size.clone());

        CommandBuilder::new("git")
            .env(&[(
                crate::git_config::GIT_CONFIG_GLOBAL,
                &arguments.git_config_path.to_string_lossy(),
            )])
            .args(&[
                "config",
                "pack.windowMemory",
                final_window_size.clone().as_str(),
            ])
            .execute(workspace.repository_path())
            .and_then(|_| async {
                let mut c = CommandBuilder::new("git").arg("gc");
                if needs_agressive {
                    c = c.args(&["--aggressive"]);
                }
                c.execute(workspace.repository_path()).await
            })
            .await
            .map_err(|e| MirroringError::CouldNotRepack {
                source: e,
                repo: workspace.repository_path().to_string_lossy().to_string(),
            })?;
    }

    if arguments.pull_only {
        tracing::info!("Configured only to pull into local cache, stopping here");
        return Ok(());
    }

    push_to_mirror_server(
        lorry_details,
        lorry_name,
        downstream_url,
        workspace,
        arguments,
    )
    .await
    .map_err(MirroringError::DownstreamPushFailed)?;

    Ok(())
}
