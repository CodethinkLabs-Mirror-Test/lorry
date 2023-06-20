//TODO perhaps change all uses of paths to the relative_path crate? It's supposed to be more cross-platform, at the very least
//TODO there are a pile of uses of printign paths that could use `.display()` instead of messy to_str
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};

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

/// The various errors that can be thrown during a mirroring operation
pub mod errors;

/// Combine cascading configuration files (TODO drop this functionality)
pub mod combine_configs;

use futures::TryFutureExt;
use logging::progress;
use lorry_specs::SingleLorry;
use thiserror::Error;
use utils::command_wrapper::{CommandBuilder, CommandExecutionError};

use a_b_switching::InternalGitDirectory;
pub use lorry_specs::extract_lorry_specs;
pub use lorry_specs::LorrySpec;

pub const DEFAULT_BRANCH_NAME: &str = "main";
pub const DEFAULT_REF_NAME: &str = "refs/heads/main";

/// Options specifying how to carry out the mirroring operation
#[derive(Debug)]
pub struct Arguments {
    /// Directory for holding intermediate git repos and other internal data
    pub working_area: PathBuf,
    /// base URL to use for pushing to mirror server. Could also be a filepath.
    pub mirror_server_base_push_url: String,

    /// base URL to use for fetching from mirror server.
    pub mirror_server_base_fetch_url: String,

    /// only mirror from upstreams, do not push to downstream mirror server
    pub pull_only: bool,

    /// Report debugging information to STDOUT
    pub verbose_logging: bool,

    /// Repack git repos when an import has been updated.
    pub repack: bool,

    //TODO Conversation with benbrown about https://gitlab.com/CodethinkLabs/lorry/lorry/-/issues/32 suggeted that we remove the tarball and bundle options as they are purely historical and unused
    ///create bundles of git repositories. `first` will only bundle if there is not already a bundle in BUNDLES (default:first)
    pub should_we_bundle: WhenToOperate,

    ///put created bundles in BUNDLES
    pub bundle_destination: PathBuf,

    ///create tarballs of git repositories. `first` will only tar if there is not already a tarball in TARBALLS (default:first)
    pub should_we_tarball: WhenToOperate,

    ///put created tarballs in DIR
    pub tarball_destination: PathBuf,

    /// Keep multiple timestamped backups
    pub keep_multiple_backups: bool,

    /// Options for to pass to `git push` when pushing to the upstream server.
    pub push_options: Vec<String>,

    /// Validate SSL/TLS server certifications. Some upstreams may not have set thiers up correctly so we should disable this if we trust them until they fix thier certificates.
    pub check_ssl_certificates: bool,

    /// The transmitter to which we send our logging to
    pub transmitter: logging::Sender,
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
    // TODO maybe it should be pushed and this error ignored?
    #[error("Could not repack the repo before pushing as requested")]
    CouldNotRepack {
        source: CommandExecutionError,
        repo: InternalGitDirectory,
    },
    #[error("Could not bundle the repo as requested - THIS WILL BE DEPRECATED SOON")]
    CouldNotBundle(CommandExecutionError),
    #[error("Could not tarball the repo as requested - THIS WILL BE DEPRECATED SOON")]
    CouldNotTar(CommandExecutionError),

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
        mirror_error: Box<MirroringError>,
    },

    /// There was an error updating the update count file of the internal working repo.
    #[error("tried to update the update count file, but failed")]
    CouldNotUpdateCountFile {
        source: std::io::Error,
        file_path: a_b_switching::CountFile,
    },

    /// While ths parser can handle this type of lorry specification, the mirroring function does not support it (yet).
    #[error("This lorry type (probably tarball) cannot be handled by the executable.")]
    LorryTypeNotImplemented,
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
    arguments: &Arguments,
) -> Result<(), MirroringError> {
    progress(
        format!("Getting {}", lorry_name),
        arguments.verbose_logging,
        &arguments.transmitter,
    )
    .await;

    let mut workspace = a_b_switching::prepare_repos(lorry_name, arguments)
        .await
        .map_err(MirroringError::CouldNotPrepareRepos)?;

    //TODO break the closure out
    workspace.run_and_swap(lorry_details, arguments).await?; //I think the lifetime error that arises if we try to pass in a closure is because the error can be passed out of the function...

    if !arguments.pull_only {
        //we should push to the mirror server
        workspace
            .with_active(lorry_details, arguments)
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
}

///Once the upstream has been pulled in successfully, we can call this function to push the results up to our downstream
///takes the path of the new active repo to push, as well as the details of the lorry (to find the remote URL as well as push options).
async fn push_to_mirror_server(
    lorry_details: &LorrySpec,
    lorry_name: &str,
    active_repo: &InternalGitDirectory,
    arguments: &Arguments,
) -> Result<(), PushToMirrorError> {
    let debug = |s: String| async move { logging::debug(&s, &arguments.transmitter).await };

    let refspecs: Vec<&str> = match lorry_details {
        LorrySpec::Git(s) => &s.refspecs,
        LorrySpec::RawFiles(m) => &m.refspecs,
        LorrySpec::Tarball(s) => &s.refspecs,
    }
    .as_ref()
    .map(|v| v.iter().map(AsRef::as_ref).collect())
    .unwrap_or(vec!["refs/heads/*:refs/heads/*", "refs/tags/*:refs/tags/*"]);
    let url_to_push_to = format!(
        "{}/{}.git",
        arguments.mirror_server_base_push_url, lorry_name
    );
    if url_to_push_to.starts_with('/') {
        //this repo is bieng pushed to the local filesystem
        //make sure it exists first
        if !PathBuf::from_str(&url_to_push_to)
            .map_err(|_| PushToMirrorError::InvalidPath(url_to_push_to.clone()))?
            .exists()
        {
            progress(
                format!(
                    "Creating local repo {} so that we can push to it",
                    &url_to_push_to
                ),
                arguments.verbose_logging,
                &arguments.transmitter,
            )
            .await;

            CommandBuilder::new("git")
                .args(&[
                    "init",
                    "--bare",
                    "-b",
                    crate::DEFAULT_BRANCH_NAME,
                    &url_to_push_to,
                ])
                .execute(active_repo, debug)
                .await
                .map_err(|e| PushToMirrorError::CouldNotInitializeRepo { source: e })?;
        }
    }

    progress(
        format!("Pushing {} to mirror at{}", lorry_name, &url_to_push_to),
        arguments.verbose_logging,
        &arguments.transmitter,
    )
    .await;
    CommandBuilder::new("git")
        .arg("push")
        .args(
            &arguments
                .push_options
                .iter()
                .map(|s| (format!("--push-option={}", s)))
                .collect::<Vec<_>>(),
        )
        .arg(&url_to_push_to)
        .args(&refspecs)
        .execute(active_repo, debug)
        .await
        .map_err(|e| PushToMirrorError::CouldNotPush { source: e })?;
    Ok(())
}

/// Carry out the mirroring opration within a properly set-up workspace.
///
/// Takes in the less up-to-date internal git repo that we are allowed to modify,
/// and carries out the approprate operations to update the it, depending on the type of repository the upstream takes, indicated by the lorry spec passed.
/// Also carries out some post-processing (repacking,tarring and bundling) if required by arguments. TODO we're going to drop the latter two!
/// These can also result in errors, not just the core mirror and update operations!
async fn try_mirror(
    lorry_details: &LorrySpec,
    lorry_name: &str,
    temp_repo: &InternalGitDirectory,
    arguments: &Arguments,
    working_dir: &Path,
) -> Result<(), MirroringError> {
    let debug = |s: String| async move { logging::debug(&s, &arguments.transmitter).await };

    let needs_agressive: bool = match lorry_details {
        LorrySpec::Git(SingleLorry {
            url,
            check_ssl_certificates,
            refspecs: _,
        }) => git_mirror::fetch_git_repo(
            temp_repo,
            url,
            arguments,
            common::should_check_certificates(
                arguments.check_ssl_certificates,
                *check_ssl_certificates,
            ),
        )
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
        }) => Err(MirroringError::LorryTypeNotImplemented),
    }?;
    if arguments.repack {
        progress(
            format!("repacking {} git repo", lorry_name),
            arguments.verbose_logging,
            &arguments.transmitter,
        )
        .await;

        // We believe 128M is a good value, but it might be useful to make it configurable in the future.
        CommandBuilder::new("git")
            .args(&["config", "pack.windowMemory", "128M"])
            .execute(temp_repo, debug)
            .and_then(|_| async {
                let mut c = CommandBuilder::new("git").arg("gc");
                if needs_agressive {
                    c = c.args(&["--aggressive"]);
                }
                c.execute(temp_repo, debug).await
            })
            .await
            .map_err(|e| MirroringError::CouldNotRepack {
                source: e,
                repo: temp_repo.clone(),
            })?;
    }

    bundle_and_tarball(arguments, lorry_name).await;

    Ok(())
}

//TODO this will be depreceated.
async fn bundle_and_tarball(arguments: &Arguments, lorry_name: &str) {
    //bundle the temporary repo
    let bundle_name = format!("{}/{}", arguments.mirror_server_base_fetch_url, lorry_name);
    let bundle_path = arguments
        .bundle_destination
        .join(quote_url(&bundle_name))
        .with_extension("bndl");
    //bundle the temp repo
    let ok_to_bundle = match (
        arguments.should_we_bundle,
        arguments.mirror_server_base_fetch_url.is_empty(),
    ) {
        (_, true) => false,
        (WhenToOperate::Never, _) => false,
        (WhenToOperate::First, false) => !bundle_path.exists(),
        (WhenToOperate::Always, false) => true,
    };

    if ok_to_bundle {
        progress(
            "Bundle functionality has been deprecated!",
            arguments.verbose_logging,
            &arguments.transmitter,
        )
        .await;
        /*
        progress(
            &format!("Building bundle {}", bundle_name),
            arguments.verbose_logging,
        );
        execute_cmd(
            "git",
            &[
                "bundle",
                "create",
                bundle_path.to_str().unwrap(), //TODO verify that it is not possible for this to return None. Docs suggest this is when the string is not UTF-8 valid
                "--branches",
                "--tags",
            ],
            temp_repo,
            &[],
            arguments,
        )
        .and_then(|_|

        //this sed program is intended to avoid the bundle having an unrecognisedd error.
        //This was present in the old `lorry` with comment:
        /*# FIXME this is a hack to avoid unrecognized headers in bundles,
        # which happens with some repositories. See
        #
        #   http://marc.info/?l=git&m=132992959317420&w=2
        #
        # for more information. From the bundle's header section, the
        # expression below will remove all garbage lines that appear
        # between the first line (the bundle format meta comment) and
        # the list of refs. */

        execute_cmd(
            "sed",
            &[
                "-i",
                "-e",
                r"1,/^[0-9a-f]\{40\}/{ /^[0-9a-f]\{40\}/!{/^[^#]/d}}",
                bundle_path.to_str().unwrap(), //This should never fail; docs say failure only occurs if the underlying path was non UTF-8. I don't think this is the case on the systems this is intended to run on
            ],
            temp_repo,
            &[],
            arguments,
        ))
        .map_err(MirroringError::CouldNotBundle)?;*/
    }

    //TODO the above is similair to the below. try to compress them
    //TODO or not since Ben Brown suggests removing these features

    //make tarball
    let tarball_name = format!("{}/{}", arguments.mirror_server_base_fetch_url, lorry_name);
    let tarball_path = arguments
        .tarball_destination
        .join(quote_url(&tarball_name))
        .with_extension("tar");
    let ok_to_tar = match (
        arguments.should_we_tarball,
        arguments.mirror_server_base_fetch_url.is_empty(),
    ) {
        (_, true) => false,
        (WhenToOperate::Never, _) => false,
        (WhenToOperate::First, false) => !tarball_path.exists(),
        (WhenToOperate::Always, false) => true,
    };

    if ok_to_tar {
        progress(
            "Tar functionality has been deprecated",
            arguments.verbose_logging,
            &arguments.transmitter,
        )
        .await;
        /*
            progress(
                &format!("Building tarball {}", tarball_name),
                arguments.verbose_logging,
            );
            let git_repo_dir = temp_repo.join(".git");

            if git_repo_dir.join("config").exists() {
                helpers::rename(
                    git_repo_dir.join("config"),
                    git_repo_dir.join("config.lorrytmp"),
                )?;
                write!(
                    File::create(git_repo_dir.join("config")).map_err(|e| {
                        MirroringError::CouldNotCreate {
                            source: e,
                            target: git_repo_dir.join("config"),
                        }
                    })?,
                    "[core]
        repositoryformatversion = 0
        filemode = true
        bare = true"
                )
                .map_err(|e| MirroringError::CouldNotWrite {
                    source: e,
                    target: git_repo_dir.join("config"),
                })?;
            }
            //TODO again, this unwrap shouldn't ever panic, but would rather eliminate the unwrap call...
            let args = ["cf", tarball_path.to_str().unwrap()]
                .into_iter()
                .chain(
                    [
                        "HEAD",
                        "objects",
                        "refs",
                        "info",
                        "packed-refs",
                        "config",
                        "branches",
                        "description",
                    ]
                    .into_iter()
                    .filter(|e| git_repo_dir.join(e).exists()),
                )
                .collect::<Vec<&str>>();

            execute_cmd("tar", &args, &git_repo_dir, &[], arguments)
                .map_err(MirroringError::CouldNotTar)?;

            if git_repo_dir.join("config").join("config.lorrytmp").exists() {
                helpers::rename(
                    git_repo_dir.join("config.lorrytmp"),
                    git_repo_dir.join("config"),
                )?
            }*/
    }
}

///convert illegal characters in the git URL to path-friendly ones. will be deprecated when `bundle-and-tarball` is likely, becuase only it calls this
fn quote_url(path: &str) -> String {
    path.chars()
        .map(|c| {
            if c.is_ascii_digit() || c.is_ascii_alphabetic() || c == '%' || c == '_' {
                c.to_string()
            } else {
                "_".to_string()
            }
        })
        .collect()
}

//Returns a vector of all the results of the mirroring operations
pub async fn mirror_many(
    lorry_specification_files: Vec<std::collections::BTreeMap<String, LorrySpec>>,
    mirroring_args: &Arguments,
) -> Vec<(String, Result<(), MirroringError>)> {
    let lorry_results = lorry_specification_files.into_iter().flat_map(|lorries| {
        lorries
            .into_iter()
            .map(|(repo_name, lorry)| async move {
                let res = mirror(&repo_name, &lorry, mirroring_args).await;
                (repo_name, res)
            })
            .collect::<Vec<_>>()
    });

    futures::future::join_all(lorry_results).await
}
