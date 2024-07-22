use std::path::{Path, PathBuf};

use tracing::Level;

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
            git_config_path: Path::new(crate::git_config::DEFAULT_GIT_CONFIG_PATH).to_path_buf(),
        }
    }
}
