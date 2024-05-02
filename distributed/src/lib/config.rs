use std::env::var;
use std::fs::read_to_string;
use std::io::Error as IoError;
use std::path::{Path, PathBuf};
use std::thread::available_parallelism;

use iso8601::{duration, Duration};
use rand::Rng;
use serde::Deserialize;
use serde_with::{serde_as, DisplayFromStr};
use thiserror::Error;
use toml::de::Error as SerializationError;
use tracing::Level;

use crate::downstream::Visibility;

#[derive(Error, Debug)]
/// A configuration related error
pub enum Error {
    #[error("IO Error")]
    Io(#[from] IoError),
    #[error("Serialization Error: {0}")]
    Serialization(#[from] SerializationError),
    #[error("Required Value is Missing: {0}")]
    RequiredValue(String),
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
        pub hostname: String,
        #[serde(default)]
        pub visibility: Visibility,
        #[serde(rename = "gitlab-private-token")]
        /// Private token for use with Gitlab. NOTE that if this value is not
        /// set Lorry will check for an environment variable named LORRY_GITLAB_PRIVATE_TOKEN
        /// and if that is not specified crash the server.
        pub gitlab_private_token: Option<String>,
        #[serde(default)]
        #[serde(rename = "gitlab-insecure-http")]
        /// if enabled non-tls communication will be prefered (useful for
        /// development or testing purposes only).
        pub insecure: bool,

        #[serde(default = "self::default_n_threads")]
        /// number of workers to spawn that a responsible for cloning repositories
        /// defaults to the number of CPUs that are available on your system.
        pub n_threads: usize,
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

    fn default_n_threads() -> usize {
        let n_cpus = available_parallelism().unwrap();
        n_cpus.get()
    }

    pub fn load_str(config: &str) -> Result<Configuration, Error> {
        let mut cfg: Configuration = toml::from_str(config)?;
        // prefer the environment variable over the configuration value
        // if it is present. If the value is not set then crash.
        let gitlab_private_token = var("LORRY_GITLAB_PRIVATE_TOKEN").ok();
        if let Some(token) = gitlab_private_token {
            cfg.gitlab_private_token = Some(token);
        }
        if cfg.gitlab_private_token.is_none() {
            return Err(Error::RequiredValue("gitlab-private-token".to_string()));
        }
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Configuration, Error> {
        let cfg_str = read_to_string(path)?;
        let cfg = load_str(&cfg_str)?;
        Ok(cfg)
    }
}

pub mod worker {
    use super::*;

    #[serde_as]
    #[derive(Clone, Debug, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    /// Settings for the creating the lorry controller server.
    pub struct Configuration {
        /// The URL the controller is listening on
        #[serde(rename = "controller-address")]
        pub controller_address: Option<reqwest::Url>, //Default:0.0.0.0:3000

        /// Username for auth when pushing to git server
        #[serde(rename = "username")]
        pub username: Option<String>,

        /// Token for minion to use when pushing to git server
        #[serde(rename = "private-token")]
        pub private_token: Option<String>,

        /// Downstream host name
        #[serde(rename = "host-name")]
        pub host_name: Option<String>,

        /// Downstream port
        #[serde(rename = "port")]
        pub port: Option<u16>,

        /// The timout to set for requests to the controller (default: 10s)
        // TODO: transition this to Duration for 2.0 release
        #[serde(rename = "timeout")]
        #[serde(default = "default_timeout")]
        pub timeout: u64,

        /// How long to wait between requests to the controller upon receiving a message that there are no jobs.
        /// Excluding this value, or setting it to 0, gives this a random value between 30 and 60 seconds.
        // TODO: transition this to Duration for 2.0 release
        #[serde(rename = "sleep")]
        #[serde(default = "default_sleep")]
        pub sleep: u64,

        ///Directory for holding intermediate git repos and other internal data (default: workd/)
        #[serde(rename = "working-area")]
        pub working_area: Option<PathBuf>,

        ///only pull from upstreams, do not push to mirror server (default:disabled)
        #[serde(rename = "pull-only")]
        pub pull_only: Option<bool>,

        ///report to STDOUT (default:disabled)
        #[serde(rename = "verbose")]
        pub verbose: Option<bool>,

        ///repack git repos when an import has been updated (default:enabled)
        #[serde(rename = "repack")]
        pub repack: Option<bool>,

        ///keep multiple timestamped backups (default:disabled)
        #[serde(rename = "keep-multiple-backups")]
        pub keep_multiple_backups: Option<bool>,

        ///option for `git push` to pass to the downstream server
        #[serde(rename = "push-options")]
        pub push_options: Option<Vec<String>>,

        ///validate SSL/TLS server certifications (default:enabled)
        #[serde(rename = "check-certs")]
        pub check_certs: Option<bool>,

        //TODO `test_parsing_only`, `log`, and `log_level` aren't used by minion, why are they here...
        ///validate `.lorry` files only, do not carry out mirroring operations. (default:disabled)
        #[serde(rename = "test-parsing-only")]
        pub test_parsing_only: Option<bool>,

        /// Maximum number of HTTP redirections to follow when downloading raw-files
        #[serde(rename = "maximum-redirects")]
        pub maximum_redirects: Option<u32>,

        /// Logging level
        #[serde(default = "self::default_log_level")]
        #[serde_as(as = "DisplayFromStr")]
        pub log_level: Level,
    }

    // default configuration values
    fn default_log_level() -> Level {
        Level::INFO
    }

    fn default_timeout() -> u64 {
        10
    }

    fn default_sleep() -> u64 {
        rand::thread_rng().gen_range(30..=60)
    }

    pub fn load_str(config: &str) -> Result<Configuration, Error> {
        let mut cfg: Configuration = toml::from_str(config)?;
        // prefer the environment variable over the configuration value
        // if it is present. If the value is not set then crash.
        let gitlab_private_token = var("LORRY_GITLAB_PRIVATE_TOKEN").ok();
        if let Some(token) = gitlab_private_token {
            cfg.private_token = Some(token);
        }
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Configuration, Error> {
        let cfg_str = read_to_string(path)?;
        let cfg = load_str(&cfg_str)?;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn config_worker_parse() {
        let config = r#"
            # Oh look a comment!
            username = "alan_partridge"
            private-token = "aha!"
            host-name = "example.com"
            port = 21
            controller-address = "http://lorry-controller:3000"
            working-area = "/work-area"
            timeout = 10
            sleep = 10

            pull-only = true
            verbose = true
            repack = true
            keep-multiple-backups = true
            push-options = ["--ooo-an-option"]
            check-certs = true
            test-parsing-only = true
            maximum-redirects = 1
            log-level = "info"
        "#;

        let config = worker::load_str(config).unwrap();

        assert_eq!(config.username, Some("alan_partridge".to_owned()));
        assert_eq!(config.private_token, Some("aha!".to_owned()));
        assert_eq!(config.host_name, Some("example.com".to_owned()));
        assert_eq!(config.port, Some(21));
        assert_eq!(
            config.controller_address,
            Some("http://lorry-controller:3000".try_into().unwrap())
        );
        assert_eq!(config.working_area, Some("/work-area".into()));
        assert_eq!(config.timeout, 10);
        assert_eq!(config.sleep, 10);

        assert_eq!(config.pull_only, Some(true));
        assert_eq!(config.verbose, Some(true));
        assert_eq!(config.repack, Some(true));
        assert_eq!(config.keep_multiple_backups, Some(true));
        assert_eq!(
            config.push_options,
            Some(vec!["--ooo-an-option".to_owned()])
        );
        assert_eq!(config.check_certs, Some(true));
        assert_eq!(config.test_parsing_only, Some(true));
        assert_eq!(config.log_level, Level::INFO);
    }
}
