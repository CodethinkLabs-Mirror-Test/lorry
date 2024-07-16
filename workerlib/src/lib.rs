//TODO perhaps change all uses of paths to the relative_path crate? It's supposed to be more cross-platform, at the very least
use lorry_specs::GCOptions;
use std::path::{Path, PathBuf};
use tracing::Level;

///Handles the internal local repos and carries out A/B switching so that there is always a stable copy
mod a_b_switching;
/// Some common methods that are used in various places but are not tightly bound to any one caller conceptually, like debug.
mod common;
///Handles mirroring upstream git repos
mod git_mirror;

///Representation of `.lorry` specification files
pub mod lorry_specs;

///Handles mirroring random files from upstream that are not checked into some VCS.
mod raw_file_import;

mod lfs;
mod workspace;

/// The various errors that can be thrown during a mirroring operation
pub mod errors;

use futures::TryFutureExt;

use git2::{Error as Libgit2Error, Repository};
use glob::Pattern;
use lorry_specs::SingleLorry;
use thiserror::Error;
use url::Url;
use utils::command_wrapper::{CommandBuilder, CommandExecutionError};

use a_b_switching::InternalGitDirectory;
pub use lorry_specs::extract_lorry_specs;
pub use lorry_specs::LorrySpec;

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
    /// There was a problem trying to create an internal repository inside the working area.
    #[error(transparent)]
    FailedToEnsureRepo(#[from] a_b_switching::EnsureGitRepoError),

    /// The upstream was a git repo. There was an error pulling from the remote.
    #[error("Failed to mirror git repo")]
    GitMirrorFailed(git_mirror::GitMirrorError),

    /// The upstream was a set of raw files. Some error was encountered tryign to check these into the internal LFS repositories.
    #[error("Failed to mirror raw files")]
    RawFileMirrorFailed(raw_file_import::RawFileMirrorError),

    /// Failed to set up the A/B switched workspace for this run of lorry.
    #[error("Could not carry out the A/B switching management operations")]
    CouldNotPrepareRepos(a_b_switching::create_workspace::WorkspaceSetupError),

    /// There was an error when pushing to the downstream mirror git repo.
    #[error("Failed to push to remote")]
    DownstreamPushFailed(PushToMirrorError),

    /// lorry was told to repack the git repository after carrying out the mirror, but this operation failed. It was not pushed.
    #[error("Could not repack the repo; it is potentially damaged")]
    CouldNotRepack {
        source: CommandExecutionError,
        repo: InternalGitDirectory,
    },

    /// There was a problem creating a directory to house the working area of this lorry.
    #[error("Could create the dir corresponding to the working area for the given repository")]
    CouldNotCreateWorkingArea {
        source: std::io::Error,
        path: PathBuf,
    },

    /// The mirror failed. When this occurs, lorry tries to take a backup of the failed run's state, hwoever, that operation failed too. Contains the original error.
    #[error("Mirror failed. We tried to move the failed repo to a backup location but failed")]
    CouldNotMoveFailedRepoToBackup {
        source: std::io::Error,
        from: InternalGitDirectory,
        to: PathBuf,
        // FIXME: Why is this recursive?
        mirror_error: Box<MirroringError>,
    },

    /// There was an error updating the update count file of the internal working repo.
    #[error("tried to update the update count file, but failed")]
    CouldNotUpdateCountFile {
        source: std::io::Error,
        file_path: a_b_switching::CountFile,
    },

    /// Indicates that the job exceeded the time it was allocated in the lorry configuration
    #[error("job exceeded the allocated timeout: {seconds}")]
    TimeoutExceeded { seconds: u64 },

    /// While ths parser can handle this type of lorry specification, the mirroring function does not support it (yet).
    #[error("This lorry type (probably tarball) cannot be handled by the executable.")]
    LorryTypeNotImplemented,
}

impl MirroringError {
    /// return the underlying status code from the error if the error is the
    /// result of an command execution failure otherwise return nothing.
    #[allow(clippy::collapsible_match)]
    pub fn status(&self) -> Option<i32> {
        match self {
            MirroringError::FailedToEnsureRepo(e) => match e {
                errors::EnsureGitRepoError::CouldNotInitializeRepo {
                    source,
                    location: _,
                } => source.status(),
                _ => None,
            },
            MirroringError::GitMirrorFailed(e) => match e {
                errors::GitMirrorError::CouldNotFetch {
                    source,
                    upstream: _,
                } => source.status(),
                errors::GitMirrorError::Command(e) => e.status(),
                _ => None,
            },
            MirroringError::RawFileMirrorFailed(e) => match e {
                errors::RawFileMirrorError::CouldNotInstallLFS(e) => e.status(),
                errors::RawFileMirrorError::CouldNotWriteConfig(e) => e.status(),
                errors::RawFileMirrorError::CouldNotRemoveUnneededFiles { source } => {
                    source.status()
                }
                errors::RawFileMirrorError::CheckInFailed {
                    source,
                    repo: _,
                    file: _,
                } => source.status(),
                _ => None,
            },
            MirroringError::CouldNotPrepareRepos(e) => match e {
                errors::WorkspaceSetupError::CouldNotEnsureTempRepo(e) => match e {
                    errors::EnsureGitRepoError::CouldNotInitializeRepo {
                        source,
                        location: _,
                    } => source.status(),
                    errors::EnsureGitRepoError::CouldNotCreateRepoFolder { source: _ } => todo!(),
                },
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

/// Mirrors a single lorry specification.
///
/// This pulls the upstream down to the local working area and pushes to the downstream, if required.
/// In between runs, A/B switching is carried out in the working area to make sure that we do not push a malformed repo to the downstream.
/// i.e breaking upstream changes will be rejected and not mirrored to the downstream.
/// This is done by keeping two internal repositories, the most recently-updated one of which may not be modified.
/// This ensures that no failure during the mirroring operation will put the most up-to-date internal repository in an invalid state.
///
/// * `lorry_name` - The name given to the mirror. This is used to find the workspace the mirror is stored in in `lorry`'s working directory.
///
/// * `lorry_details` - The specifications of the mirror, such as its remote location, and what form it takes.
///
/// * `arguments` - Specifications for how to carry out the mirror, such as the location of the downstream or the logging level.
pub async fn mirror(
    lorry_name: &str,
    lorry_details: &LorrySpec,
    mirror_server_base_url: &Url,
    arguments: &Arguments,
) -> Result<(), MirroringError> {
    tracing::info!("Getting {}", lorry_name);

    let mut workspace = a_b_switching::prepare_repos(lorry_name, arguments)
        .await
        .map_err(MirroringError::CouldNotPrepareRepos)?;

    //TODO break the closure out
    workspace.run_and_swap(lorry_details, arguments).await?;

    if !arguments.pull_only {
        //we should push to the mirror server
        workspace
            .with_active(lorry_details, mirror_server_base_url, arguments)
            .await
            .map_err(MirroringError::DownstreamPushFailed)?;
    }
    Ok(())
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

///Once the upstream has been pulled in successfully, we can call this function to push the results up to our downstream
///takes the path of the new active repo to push, as well as the details of the lorry (to find the remote URL as well as push options).
async fn push_to_mirror_server(
    lorry_details: &LorrySpec,
    lorry_name: &str,
    mirror_server_base_url: &Url,
    active_repo: &InternalGitDirectory,
    arguments: &Arguments,
) -> Result<(), PushToMirrorError> {
    let url_to_push_to = mirror_server_base_url.join(&format!("{lorry_name}.git"))?;

    if url_to_push_to.scheme() == "file" {
        let url_to_push_to = url_to_push_to
            .to_file_path()
            .map_err(|_| PushToMirrorError::InvalidPath(url_to_push_to.to_string()))?;
        //this repo is bieng pushed to the local filesystem
        //make sure it exists first
        if !url_to_push_to.exists() {
            tracing::info!("Creating local repository: {:?}", url_to_push_to);
            CommandBuilder::new("git")
                .args(&[
                    "init",
                    "--bare",
                    "-b",
                    crate::DEFAULT_BRANCH_NAME,
                    &url_to_push_to.to_string_lossy(),
                ])
                .execute(active_repo)
                .await
                .map_err(|e| PushToMirrorError::CouldNotInitializeRepo { source: e })?;
        }
    }

    let mut glob_patterns: Vec<Pattern> = Vec::new();

    tracing::debug!("Pushing {} to mirror at {:?}", lorry_name, &url_to_push_to);

    match lorry_details {
        LorrySpec::Git(git_spec) => {
            if git_spec.lfs.is_some_and(|lfs| lfs) {
                if let Err(err) = CommandBuilder::new("git")
                    .args(&["lfs", "install", "--local"])
                    .execute(active_repo)
                    .await
                {
                    tracing::debug!("worker unable to push lfs objects: {:?}", err);
                }
            };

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
    let repository = Repository::open(active_repo)?;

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
            .execute(active_repo)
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

/// Carry out the mirroring opration within a properly set-up workspace.
///
/// Takes in the less up-to-date internal git repo that we are allowed to modify,
/// and carries out the approprate operations to update the it, depending on the type of repository the upstream takes, indicated by the lorry spec passed.
/// Also carries out some post-processing (repacking) if required by arguments.
/// These can also result in errors, not just the core mirror and update operations!
async fn try_mirror(
    lorry_details: &LorrySpec,
    lorry_name: &str,
    temp_repo: &InternalGitDirectory,
    arguments: &Arguments,
    working_dir: &Path,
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
        }) => git_mirror::Fetch {
            git_repo: temp_repo,
            upstream_url: url,
            check_certificates: common::should_check_certificates(
                arguments.check_ssl_certificates,
                *check_ssl_certificates,
            ),
            lfs: *lfs,
            use_git_binary: arguments.use_git_binary,
            n_pack_threads: arguments.pack_threads,
        }
        .fetch()
        .await
        .map_err(MirroringError::GitMirrorFailed)
        .map(|_| false),

        LorrySpec::RawFiles(raw_files) => {
            raw_file_import::mirror_raw_file_into_lfs(raw_files, working_dir, temp_repo, arguments)
                .await
                .map_err(MirroringError::RawFileMirrorFailed)
                .map(|_| false)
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
            .args(&[
                "config",
                "pack.windowMemory",
                final_window_size.clone().as_str(),
            ])
            .execute(temp_repo)
            .and_then(|_| async {
                let mut c = CommandBuilder::new("git").arg("gc");
                if needs_agressive {
                    c = c.args(&["--aggressive"]);
                }
                c.execute(temp_repo).await
            })
            .await
            .map_err(|e| MirroringError::CouldNotRepack {
                source: e,
                repo: temp_repo.clone(),
            })?;
    }

    Ok(())
}
