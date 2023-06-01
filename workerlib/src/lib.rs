use std::{
    path::{Path, PathBuf},

};



///Handles the internal local repos and carries out A/B switching so that there is always a stable copy
mod a_b_switching;
///Command builder that supplies deaults to reduce verbosity of git calls
mod command_wrapper;

///Representation of `.lorry` specification files
mod lorry_specs;





use logging::progress;

use thiserror::Error;


pub use lorry_specs::extract_lorry_specs;
pub use lorry_specs::LorrySpec;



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
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum WhenToOperate {
    First,

    Never,

    Always,
}








/// Top-level error type containing all possible errors during a mirroring operation.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum MirroringError {
    /// There was a problem trying to create an internal repository inside the working area.
    #[error(transparent)]
    FailedToEnsureRepo(#[from] a_b_switching::EnsureGitRepoError),

   

    /// Failed to set up the A/B switched workspace for this run of lorry.
    #[error("Could not carry out the A/B switching management operations")]
    CouldNotPrepareRepos(a_b_switching::create_workspace::WorkspaceSetupError),

   

 
    /// There was a problem creating a directory to house the working area of this lorry.
    #[error("Could create the dir corresponding to the working area for the given repository")]
    CouldNotCreateWorkingArea {
        source: std::io::Error,
        path: PathBuf,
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
pub fn mirror(
    lorry_name: &str,
    lorry_details: &LorrySpec,
    arguments: &Arguments,
) -> Result<(), MirroringError> {
    progress(
        &format!("Getting {}", lorry_name),
        arguments.verbose_logging,
    );

    let mut workspace = a_b_switching::prepare_repos(lorry_name, arguments)
        .map_err(MirroringError::CouldNotPrepareRepos)?;

   
    Ok(())
}
