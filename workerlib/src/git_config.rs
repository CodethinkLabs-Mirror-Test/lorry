use std::fs::{metadata, write};
use std::io::Error as IoError;
use std::path::PathBuf;

use git2::{Config as GitConfig, Error as GitError};

/// Default path used to setup Lorry's git configuration file.
/// TODO: Should support XDG style configuration and maybe others.
pub const DEFAULT_GIT_CONFIG_PATH: &str = "lorry.gitconfig";

/// Environment variable that specifies where the global git configuration is
/// located. This needs to be configured each time we shell out to Git.
pub const GIT_CONFIG_GLOBAL: &str = "GIT_CONFIG_GLOBAL";

/// An error that occurred while access the global git configuration.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Git Configuration Invalid: {0}")]
    Git(#[from] GitError),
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
    pub fn setup(&self, admin_email: &str) -> Result<(), Error> {
        if metadata(&self.0).is_err() {
            write(&self.0, [])?;
        }
        let mut cfg = GitConfig::open(&self.0)?;
        cfg.set_str("user.name", "Lorry")?;
        cfg.set_str("user.email", admin_email)?;
        Ok(())
    }
}
