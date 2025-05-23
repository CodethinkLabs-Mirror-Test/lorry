//!
//! Configure the global settings of all git-binary based operations.
//!

use git2::{Config as GitConfig, Error as GitError};
use std::fs::{metadata, write};
use std::io::Error as IoError;
use std::path::{Path, PathBuf};

/// The default branch to use when initializing and creating commits, this
/// currently only effects LFS backed raw-file repositories.
pub const DEFAULT_GIT_BRANCH: &str = "main";

/// Default path used to setup Lorry's git configuration file.
/// TODO: Should support XDG style configuration and maybe others.
pub const DEFAULT_GIT_CONFIG_PATH: &str = "lorry.gitconfig";

/// Environment variable that specifies where the global git configuration is
/// located. This needs to be configured each time we shell out to Git.
pub const GIT_CONFIG_GLOBAL: &str = "GIT_CONFIG_GLOBAL";

/// Default username used for basic authentication during LFS operations
pub const GITLAB_OAUTH_USER: &str = "oauth2";

/// An error that occurred while access the global git configuration.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Could not serialize git configuration
    #[error("Git Configuration Invalid: {0}")]
    Git(#[from] GitError),

    /// IO error
    #[error("IO Failure: {0}")]
    Io(#[from] IoError),
}

/// Ensure that the global git configuration is initialized and has the correct
/// contents. Each time Lorry starts up this file will be setup with required
/// values but additional options can be added as desired.
pub struct Config(pub PathBuf);

impl Config {
    /// Setup the Lorry specific git configuration, admin_contact should be a
    /// valid e-mail address and will be used in automated commits made by
    /// Lorry.
    #[tracing::instrument(skip_all, fields(git_cfg_path = self.0.to_str()))]
    pub fn setup(
        &self,
        git_identity: (&str, &str),
        n_threads: i64,
        no_ssl_verify: bool,
        http_version: Option<&str>,
        ask_pass_program: &Path,
        git_credentials_file: Option<&Path>,
    ) -> Result<(), Error> {
        if metadata(&self.0).is_err() {
            write(&self.0, [])?;
        }
        let mut cfg = GitConfig::open(&self.0)?;
        cfg.set_str("user.name", git_identity.0)?;
        cfg.set_str("user.email", git_identity.1)?;

        // Do not fork a background process for doing garbage collection
        cfg.set_bool("gc.autodetach", false)?;

        // Number of threads used when pushing to a remote
        cfg.set_i64("pack.threads", n_threads)?;

        // If ssl cerficates from http sources should be verified
        cfg.set_bool("http.sslVerify", !no_ssl_verify)?;

        // Specify the HTTP version
        if let Some(version) = http_version {
            cfg.set_str("http.version", version)?;
        }

        // Extra header exposed by Lorry
        cfg.set_str("http.extraHeader", crate::LORRY_VERSION_HEADER)?;

        // Default branch when initializing repositories
        cfg.set_str("init.defaultBranch", DEFAULT_GIT_BRANCH)?;

        // Global credential specifier used only for LFS operations with
        // downstream gitlab, defaults to reading LORRY_GITLAB_PRIVATE_TOKEN
        cfg.set_str("credential.username", GITLAB_OAUTH_USER)?;

        // Program responsible for reading the downstream oauth password
        cfg.set_str("core.askPass", &ask_pass_program.to_string_lossy())?;

        // Workerlib access to git credentials
        if let Some(gitcredentials_path) = git_credentials_file {
            cfg.set_str(
                "credential.helper",
                &format!("store --file {}", gitcredentials_path.display()),
            )?;
        }

        tracing::debug!("Initialized git config");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_config::Config as GitConfig;
    use tempfile::tempdir;

    #[test]
    pub fn test_rawfile_init() {
        let test_dir = tempdir().unwrap();
        let git_config_path = test_dir.path().join("gitconfig");
        let git_config = GitConfig(git_config_path);
        git_config
            .setup(
                ("Lorry", "hello@example.org"),
                1,
                false,
                Some("HTTP/1.1"),
                Path::new("/dev/null"),
                None,
            )
            .unwrap();
    }
}
