use std::fs::read_to_string;
use std::io::Error as IoError;
use std::path::{Path, PathBuf};

use iso8601::{duration, Duration};
use serde::Deserialize;
use serde_with::{serde_as, DisplayFromStr};
use thiserror::Error;
use toml::de::Error as SerializationError;
use tracing::Level;
use url::Url;

use crate::downstream::Visibility;

#[derive(Error, Debug)]
/// A configuration related error
pub enum Error {
    #[error("IO Error")]
    Io(#[from] IoError),
    #[error("Serialization Error: {0}")]
    Serialization(#[from] SerializationError),
}

pub mod controller {
    use super::*;

    #[serde_as]
    #[derive(Clone, Debug, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    /// Settings for the creating the lorry controller server.
    pub struct Configuration {
        /// Local directory populated with configuration files. This will be populated when the /read_config
        /// endpoint is called. Initially, this is not read, and the endpoint must be called for controller
        /// to read in the configuration. This includes information about what we want to mirror.
        pub configuration_directory: PathBuf,
        /// A URL representing a remote Lorry configuration in a Git repository.
        /// If the URL is not specified the configuration will be read directly
        /// from configuration_directory.
        pub confgit_url: Option<String>,
        #[serde(default = "self::default_confgit_branch")]
        pub confgit_branch: String,
        /// The period between lorry's attempt to re-read the confgit
        ///
        /// Defaults to 2 minutes.
        ///
        /// Note, lorry reads the confgit immediately at startup, regardless of the
        /// value set here.
        #[serde(default = "self::default_confgit_update_period")]
        pub confgit_update_period: Duration,
        /// Path to the state database. If there is no database at this path, one will be created.
        #[serde(default = "self::default_state_db")]
        #[serde(rename = "statedb")]
        pub state_db: String,
        /// The period between lorry's removal of ghost jobs
        ///
        /// Defaults to 2 minutes.
        #[serde(default = "self::default_remove_ghost_period")]
        pub remove_ghost_period: Duration,
        #[serde(default = "self::default_log_level")]
        #[serde_as(as = "DisplayFromStr")]
        pub log_level: Level,
        /// port to listen on for income HTTP connections
        pub port: u16,
        // "gitlab downstream" hacks
        // all there is support for is gitlab
        // TODO: Support more targets
        pub hostname: Url,
        #[serde(default)]
        pub visibility: Visibility,
        #[serde(rename = "gitlab-private-token")]
        pub gitlab_private_token: String,
        #[serde(default)]
        #[serde(rename = "gitlab-insecure-http")]
        pub gitlab_insecure_http: bool,
    }

    // default configuration values

    fn default_log_level() -> Level {
        Level::INFO
    }

    fn default_confgit_branch() -> String {
        "main".into()
    }

    fn default_state_db() -> String {
        "db".into()
    }

    fn default_confgit_update_period() -> Duration {
        duration("PT2M").unwrap()
    }

    fn default_remove_ghost_period() -> Duration {
        duration("PT2M").unwrap()
    }

    pub fn load_str(config: &str) -> Result<Configuration, Error> {
        let cfg = toml::from_str(config)?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Configuration, Error> {
        let cfg_str = read_to_string(path)?;
        let cfg = load_str(&cfg_str)?;
        Ok(cfg)
    }
}

pub mod worker {
    // TODO
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn config_controller_parse() {
        let config = r#"
            statedb = "/db/go/here"
            hostname = "http://localhost:9999"
            configuration-directory = "/config/go/here"
            confgit-url = "/come/git/your/config"
            confgit-update-period = "PT30H"
            remove-ghost-period = "PT20S"
            confgit-branch = "hi/im/a/branch"
            port = 20
            log-level = "debug"
            gitlab-private-token = "super-secret-token"
        "#;

        let config = controller::load_str(config).unwrap();

        assert_eq!(config.state_db, "/db/go/here".to_string());
        assert_eq!(
            config.configuration_directory,
            Path::new("/config/go/here").to_path_buf()
        );
        assert_eq!(
            config.confgit_url.unwrap(),
            "/come/git/your/config".to_string()
        );
        assert_eq!(config.confgit_update_period, "PT30H".parse().unwrap());
        assert_eq!(config.remove_ghost_period, "PT20S".parse().unwrap());
        assert_eq!(config.confgit_branch, "hi/im/a/branch".to_string());
        assert_eq!(config.port, 20);
        assert_eq!(config.log_level, Level::DEBUG);
    }
}
