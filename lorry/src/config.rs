//!
//! Config for the overall Lorry programme (not individual Lorries)
//!

use crate::downstream::Visibility;
use iso8601::{duration, Duration};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use manifest::namespace::Namespace;
use manifest::Manifest;
use serde::Deserialize;
use serde_with::{serde_as, DisplayFromStr};
use std::env::var;
use std::fmt;
use std::fs::read_to_string;
use std::io::Error as IoError;
use std::path::{Path, PathBuf};
use std::thread::available_parallelism;
use thiserror::Error;
use toml::de::Error as SerializationError;
use tracing::Level;
use url::Url;

const DEFAULT_CONFIG_UPDATE_PERIOD: &str = "PT2M";
const DEFAULT_CONFIG_CONNECTION_TIMEOUT: &str = "PT5S";
const DEFAULT_CONFIG_REMOTE_BRANCH: &str = "main";

/// Default HTTP/HTTPS used for cloning operations
pub const DEFAULT_INSECURE_HTTP: bool = false;

/// Default number of failed mirrors before an email is sent to recipients
pub const DEFAULT_ALERT_THRESHOLD: u32 = 3;

/// A configuration related error
#[derive(Error, Debug)]
pub enum Error {
    #[error("IO Error")]
    Io(#[from] IoError),

    #[error("Serialization Error: {0}")]
    Serialization(#[from] SerializationError),

    #[error("Required Value is Missing: {0}")]
    RequiredValue(String),

    #[error("Conflicting Values: {0}")]
    ConflictingValue(String),
}

/// Configuration for a Lorry downstream host
///
/// Note that we currently support Gitlab and local downstreams only.
/// # Configuration
/// ```yaml
/// [downstream]
/// kind = "local"
/// base-dir = "./mirrors"
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
#[serde(rename_all = "kebab-case")]
pub enum Downstream {
    /// Gitlab downstream host
    Gitlab {
        hostname: String,
        username: Option<String>,
        #[serde(rename = "insecure-http")]
        #[serde(default = "Downstream::insecure")]
        insecure: bool,
        #[serde(rename = "private-token")]
        gitlab_private_token: Option<String>,
        #[serde(rename = "private-token-file")]
        gitlab_private_token_file: Option<PathBuf>,
    },
    /// Local downstream host
    Local {
        /// Directory to store mirrors to on disk
        #[serde(rename = "base-dir")]
        base_dir: PathBuf,
    },
}

impl Downstream {
    fn insecure() -> bool {
        DEFAULT_INSECURE_HTTP
    }
}

impl Default for Downstream {
    fn default() -> Self {
        Self::Gitlab {
            hostname: String::from("localhost"),
            username: None,
            insecure: Downstream::insecure(),
            gitlab_private_token: None,
            gitlab_private_token_file: None,
        }
    }
}
/// Mechanism to use for cloning, fetching and remote connections
///
/// # Configuration
///
/// ```yaml
/// [clone]
/// engine = "GitBinary"
/// ```
#[derive(Default, Debug, Deserialize, Clone)]
pub enum CloneEngine {
    /// Git binaries
    #[default]
    GitBinary,
    /// Git2 bindings
    Libgit2,
}

/// HTTP version configuration for Git binaries
///
/// Libgit2 does not support HTTP version configuration.
///
/// # Example
///
/// ```yaml
/// http-version = "HTTP/2"
/// ```
#[derive(Default, Deserialize, Debug, Clone, PartialEq)]
pub enum HttpVersion {
    /// Use HTTP/1.1
    #[default]
    #[serde(rename = "HTTP/1.1")]
    V1,
    /// Alternatively, use HTTP/2
    #[serde(rename = "HTTP/2")]
    V2,
}

impl fmt::Display for HttpVersion {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            HttpVersion::V1 => write!(f, "HTTP/1.1"),
            HttpVersion::V2 => write!(f, "HTTP/2"),
        }
    }
}
/// Clone options
///
/// As of Lorry 2.5 this is also used to configure remote connections.
///
/// # Configuration
///
/// ```yaml
/// [clone]
/// engine = "GitBinary"
/// n-threads = 8
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[serde(default)]
pub struct Clone {
    /// Tool to use to accomplish mirroring the remote, can be libgit2 or
    /// the native git binary. Each option has different performance and
    /// security implications.
    pub engine: CloneEngine,
    /// Number of threads to use for cloning, this setting only effects
    /// the operation when using the git binary
    pub n_threads: usize,
}

impl Default for Clone {
    fn default() -> Self {
        Clone {
            engine: CloneEngine::GitBinary,
            n_threads: 1,
        }
    }
}

/// Connection encryption for smtp notifications
///
/// # Arguments
///
/// * Starttls: Starttls required
/// * Required: Connection 100% over TLS
/// * None: Insecure
#[derive(Default, Debug, Deserialize, Clone)]
pub enum SmtpSecurity {
    /// Initiate upgrade to TLS
    #[default]
    Starttls,
    /// Require TLS
    Required,
    /// Insecure
    None,
}

/// Configuration for SMTP notifications
///
/// # Configuration
///
/// ```yaml
/// [smtp]
/// endpoint = "127.0.0.1"
/// port = 2525
/// password = "password"
/// base-url = "http://127.0.0.1:3000"
/// from-address = "lorry@example.org"
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Smtp {
    pub endpoint: String,
    pub port: Option<u16>,
    pub security: SmtpSecurity,
    pub username: Option<String>,
    pub password: Option<String>,
    /// From email address
    #[serde(default = "Smtp::default_from_address")]
    pub from_address: String,
    /// Url used in construction of links sent in e-mail notifications
    pub base_url: Option<String>,
    /// Number of failed runs before notification
    pub alert_threshold: Option<u32>,
}

impl Smtp {
    /// Lettre configuration using supplied endpoint and security settings
    pub fn tls_config(&self) -> Tls {
        match self.security {
            SmtpSecurity::Required => {
                Tls::Wrapper(TlsParameters::new(self.endpoint.clone()).unwrap())
            }
            SmtpSecurity::Starttls => {
                Tls::Required(TlsParameters::new(self.endpoint.clone()).unwrap())
            }
            SmtpSecurity::None => Tls::None,
        }
    }

    fn default_from_address() -> String {
        String::from("lorry@localhost")
    }
}

/// Configure the alert recipients for specified mirrors
///
/// This is defined as a sub-table within the SMTP table.
///
/// # Configuration
///
/// ```yaml
/// [[alert-groups]]
/// recipient = "fuu@example.org"
/// pattern = ".*"
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct AlertGroup {
    /// fuu@example.org
    pub recipient: String,

    /// ".*"
    pub pattern: String,
}

/// Use Tracing to provide event-based diagnostics for Lorry
///
/// Levels are from Error | Warn | Info | Debug
///
/// # Example
///
/// ```yaml
/// [logging]
/// level: "INFO"
/// ```
#[serde_as]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Logging {
    /// Logging level
    #[serde_as(as = "DisplayFromStr")]
    #[serde(default = "Logging::default_level")]
    pub level: Level,
}

impl Logging {
    fn default_level() -> Level {
        Level::INFO
    }
}

impl Default for Logging {
    fn default() -> Self {
        Logging {
            level: Logging::default_level(),
        }
    }
}
/// Configuration source which can either be a directory on disk or a remote
/// git repository.
///
/// # Configuration
///
/// ```yaml
/// [config-source]
/// kind = "local"
/// path = "./example"
/// update-period = "PT1M"
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
#[serde(rename_all = "kebab-case")]
pub enum ConfigSource {
    /// Pull configuration from disk
    Local {
        /// Path to load configuration files from
        path: PathBuf,
        /// Frequency at which to scan the directory for new configuration
        #[serde(rename = "update-period")]
        #[serde(default = "ConfigSource::update_period")]
        update_period: Duration,
    },
    /// Pull configuration from a remote Git repository
    Repository {
        /// Remote URL to clone the remote Git repository from
        url: String,
        /// Git branch to checkout after updates
        #[serde(default = "ConfigSource::branch")]
        branch: String,
        /// Frequency at which to poll the remote repository for changes
        #[serde(rename = "update-period")]
        #[serde(default = "ConfigSource::update_period")]
        update_period: Duration,
        /// The timeout period Lorry will attempt to connect to a remote
        #[serde(rename = "connection-timeout")]
        #[serde(default = "ConfigSource::connection_timeout")]
        connection_timeout: Duration,
        #[serde(rename = "confgit-token")]
        confgit_token: Option<String>,
        #[serde(rename = "confgit-token-file")]
        confgit_token_file: Option<PathBuf>,
    },
}

impl ConfigSource {
    fn branch() -> String {
        DEFAULT_CONFIG_REMOTE_BRANCH.to_string()
    }

    fn update_period() -> Duration {
        duration(DEFAULT_CONFIG_UPDATE_PERIOD).unwrap()
    }

    fn connection_timeout() -> Duration {
        duration(DEFAULT_CONFIG_CONNECTION_TIMEOUT).unwrap()
    }
}

impl Default for ConfigSource {
    fn default() -> Self {
        Self::Local {
            path: PathBuf::from("config"),
            update_period: ConfigSource::update_period(),
        }
    }
}

/// Settings for Lorry's Git config
///
/// # Configuration
///
/// ```
// [git-config]
/// username = "Lorry"
/// email = "lorry@example.org"
/// askpass-program = "./contrib/lorry-askpass"
/// config-path = "/etc/lorry/.gitconfig"
/// credentials-file = "./.gitcredentials"
/// ```
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "kebab-case")]
pub struct GitConfig {
    /// Username displayed on Lorry Commits
    #[serde(default = "GitConfig::username")]
    pub username: String,
    /// Email displayed on Lorry Commits
    #[serde(default = "GitConfig::email")]
    pub email: String,
    /// Authentication credentials for push operations
    #[serde(default = "GitConfig::askpass_program")]
    pub askpass_program: PathBuf,
    /// Path to gitconfig
    #[serde(default = "GitConfig::path")]
    pub path: PathBuf,
    /// Path to git credentials file
    pub credentials_file: Option<PathBuf>,
}

impl GitConfig {
    fn username() -> String {
        String::from("Lorry")
    }

    fn email() -> String {
        String::default()
    }

    fn askpass_program() -> PathBuf {
        PathBuf::from("lorry-askpass")
    }

    fn path() -> PathBuf {
        PathBuf::from(workerlib::git_config::DEFAULT_GIT_CONFIG_PATH)
    }
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            username: GitConfig::username(),
            email: GitConfig::email(),
            askpass_program: GitConfig::askpass_program(),
            path: GitConfig::path(),
            credentials_file: None,
        }
    }
}

/// TokenSource is used to load a sensitive token value which can either come
/// from an environment variable or from a file on disk.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
#[serde(rename_all = "kebab-case")]
pub enum TokenSource {
    Environment {
        /// Name of the environment variable containing a secret token
        name: String,
    },
    File {
        /// Path to a file containing a secret token
        path: PathBuf,
    },
}

/// Authentication mechanism used when constructing HTTP URLs when cloning
/// remote manifests.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
#[serde(rename_all = "kebab-case")]
pub enum Authentication {
    /// Basic authentication constructs a URL based on a username/password.
    /// When using a Gitlab downstream this looks like
    /// https://oauth2:$SECRET@gitlab.example.org
    Basic {
        username: String,
        source: TokenSource,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
#[serde(rename_all = "kebab-case")]
pub enum UrlSource {
    /// Authenticate over HTTP possibly with basic authentication.
    Http {
        url: String,
        authentication: Option<Authentication>,
    },
    /// Authenticate with the remote source over SSH, private key files are
    /// expected to be generated and present on the server.s
    #[allow(dead_code)] // TODO
    Ssh {
        hostname: String,
        username: Option<String>,
        port: Option<u16>,
    },
}

impl UrlSource {
    // FIXME move to helper lib / url_builder.rs
    // FIXME errors
    pub fn authenticated(&self) -> Url {
        match self {
            UrlSource::Http {
                url,
                authentication,
            } => {
                let mut parsed = Url::parse(url).unwrap();
                match authentication {
                    Some(Authentication::Basic { username, source }) => {
                        parsed.set_username(username).unwrap();
                        match source {
                            TokenSource::Environment { name } => {
                                let env_value = std::env::var_os(name).unwrap();
                                parsed
                                    .set_password(Some(
                                        env_value.to_string_lossy().to_string().as_str(),
                                    ))
                                    .unwrap();
                            }
                            TokenSource::File { path } => {
                                let password = std::fs::read_to_string(path.as_path()).unwrap();
                                parsed.set_username(username).unwrap();
                                parsed.set_password(Some(&password)).unwrap();
                            }
                        };
                        parsed
                    }
                    None => parsed,
                }
            }
            UrlSource::Ssh {
                hostname: _,
                username: _,
                port: _,
            } => unimplemented!(),
        }
    }
}

/// Root of Configuration for Lorry
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
#[serde(rename_all = "kebab-case")]
pub enum ManifestSource {
    /// Static configuration defined in the main Lorry config file
    Static {
        #[serde(default = "Namespace::default")]
        namespace: Namespace,
        manifest: Manifest,
    },
    /// Load a manifest configuration from a file
    Local {
        #[serde(default = "Namespace::default")]
        namespace: Namespace,
        /// Path to load configuration files from
        path: PathBuf,
    },
    /// Load a manifest configuration from a remote repository
    #[allow(dead_code)]
    Repository {
        #[serde(default = "Namespace::default")]
        namespace: Namespace,
        /// Remote URL to clone the remote Git repository from
        url: UrlSource,
        /// Git branch to checkout after updates
        #[serde(default = "ConfigSource::branch")]
        branch: String,
        /// Path within the repository to load the manifest from
        #[serde(default = "ManifestSource::default_file_path")]
        file_path: String,
        /// Frequency at which to poll the remote repository for changes
        #[serde(rename = "update-period")]
        #[serde(default = "ConfigSource::update_period")]
        update_period: Duration,
        /// The timeout period Lorry will attempt to connect to a remote
        #[serde(rename = "connection-timeout")]
        #[serde(default = "ConfigSource::connection_timeout")]
        connection_timeout: Duration,
    },
}

impl ManifestSource {
    pub fn default_file_path() -> String {
        "manifest.toml".to_string()
    }
}

/// Settings for the creating the lorry controller server.
#[serde_as]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[serde(default)]
pub struct Configuration {
    /// Local directory populated with configuration files. This will be
    /// populated when the `/read_config` endpoint is called. Initially, this
    /// is not read, and the endpoint must be called for controller to read in
    /// the configuration. This includes information about what we want to mirror.
    #[deprecated]
    pub configuration_directory: Option<PathBuf>,

    /// A URL representing a remote Lorry configuration in a Git repository.
    ///
    /// If the URL is not specified the configuration will be read directly
    /// from configuration_directory.
    #[deprecated]
    pub confgit_url: Option<String>,

    /// Branch to checkout in your working directory
    #[deprecated]
    pub confgit_branch: Option<String>,

    /// The period between lorry's attempt to re-read the confgit
    ///
    /// Defaults to 2 minutes.
    ///
    /// Note, Lorry reads the confgit immediately at startup, regardless of the
    /// value set here.
    #[deprecated]
    pub confgit_update_period: Option<Duration>,

    #[deprecated]
    /// The timeout allocated for connecting to Gitlab when using a remote confgit.
    pub confgit_connection_timeout_secs: Option<Duration>,

    /// Path to the state database. If there is no database at this path, one
    /// will be created.
    #[serde(rename = "statedb")]
    pub state_db: String,

    /// Tracing logging level ERROR|WARN|INFO|DEBUG|TRACE
    #[deprecated]
    #[serde_as(as = "Option<DisplayFromStr>")]
    pub log_level: Option<Level>,

    /// Settings for Lorry diagnostics
    pub logging: Logging,
    /// Port to listen on for incoming HTTP connections
    pub port: u16,

    #[deprecated]
    /// The hostname (and optional port number) of the downstream mirror
    /// e.g. `127.0.0.1:9999`
    pub hostname: Option<String>,

    pub downstream: Downstream,

    /// Visibility of Git repository
    pub visibility: Visibility,

    #[deprecated]
    /// Private token for use with Gitlab
    ///
    /// NOTE: if this value is not set Lorry will check for an environment
    /// variable named LORRY_GITLAB_PRIVATE_TOKEN and if that is not specified
    /// crash the server.
    #[serde(rename = "gitlab-private-token")]
    pub gitlab_private_token: Option<String>,

    #[deprecated]
    /// A file that contains a private token for Gitlab
    #[serde(rename = "gitlab-private-token-file")]
    pub gitlab_private_token_file: Option<PathBuf>,

    #[deprecated]
    /// Token for accessing a remote configuration
    #[serde(rename = "gitlab-private-confgit-token")]
    pub gitlab_private_confgit_token: Option<String>,

    #[deprecated]
    /// Token file for accessing a remote configuration
    #[serde(rename = "gitlab-private-confgit-token-file")]
    pub gitlab_private_confgit_token_file: Option<PathBuf>,

    #[deprecated]
    /// If enabled non-TLS communication will be prefered (useful for
    /// development or testing purposes only)
    #[serde(rename = "gitlab-insecure-http")]
    pub insecure: Option<bool>,

    /// Number of workers to spawn that a responsible for cloning repositories
    /// defaults to the number of CPUs that are available on your system.
    pub n_threads: usize,

    #[deprecated]
    // Worker/thread settings below
    /// Username for auth when pushing to git server
    #[serde(rename = "username")]
    pub username: Option<String>,

    /// Maximum number of HTTP redirections to follow when downloading raw-files
    #[serde(rename = "maximum-redirects")]
    pub maximum_redirects: Option<u32>,

    /// Path to where Lorry's workspace is on disk
    pub working_area: PathBuf,

    /// Clone/fetch/remote related options.
    pub clone: Clone,

    /// Configure the user in automated commit messages
    pub git_config: GitConfig,

    /// Configure the git commit email
    #[deprecated]
    pub email: Option<String>,

    #[deprecated]
    /// Path to the managed git configuration file
    pub git_config_path: Option<PathBuf>,

    #[deprecated]
    /// Path to the program that returns the basic authentication password
    /// when pushing updates via LFS
    pub askpass_program: Option<PathBuf>,

    /// When enabled any raw-file mirror without a sha256sum will cause the
    /// mirror operation to fail with a Sha256sumNotSpecified error.
    #[serde(rename = "sha256sums-required")]
    pub sha256sums_required: Option<bool>,

    /// The "depth" at which to expose namespaced metrics. Lorrys have a
    /// concatanated path name associated with them e.g. sources/github/fuu.
    /// Metrics are exposed via prometheus to based on this value so that
    /// "mirror owners" can be alerted when failures or miss-configurations
    /// occur in mirrors that they are responsible for.
    pub namespace_depth: usize,

    #[deprecated]
    /// The path to a credentials store that only works with the git binary.
    /// More on the credentials store in the
    /// [git documentation](https://git-scm.com/docs/git-credential-store)
    /// Format your file according to this
    /// [storage format](https://git-scm.com/docs/git-credential-store)
    pub git_credentials_file: Option<PathBuf>,

    /// SMTP notification related options.
    pub smtp: Option<Smtp>,

    /// Specify alert recipients for mirrors.
    pub alert_groups: Option<Vec<AlertGroup>>,

    /// Version of HTTP used for git binary operations.
    pub http_version: HttpVersion,

    /// Source to load Lorry configuration from, either a directory or a git
    /// repository.
    pub config_source: ConfigSource,

    #[serde(rename = "manifests")]
    pub manifests: Option<Vec<ManifestSource>>,
}

impl Default for Configuration {
    #[allow(deprecated)]
    fn default() -> Self {
        Configuration {
            config_source: ConfigSource::default(),
            configuration_directory: None,
            confgit_url: None,
            confgit_branch: None,
            confgit_update_period: None,
            state_db: String::from("db"),
            log_level: None,
            logging: Logging::default(),
            git_config: GitConfig::default(),
            email: None,
            downstream: Downstream::default(),
            hostname: None,
            username: None,
            port: 3000,
            insecure: None,
            gitlab_private_token: None,
            gitlab_private_token_file: None,
            visibility: Visibility::default(),
            gitlab_private_confgit_token: None,
            gitlab_private_confgit_token_file: None,
            n_threads: available_parallelism().unwrap().get(),
            maximum_redirects: None,
            working_area: PathBuf::from("workd"),
            clone: Clone::default(),
            git_config_path: None,
            git_credentials_file: None,
            askpass_program: None,
            sha256sums_required: None,
            namespace_depth: 4,
            confgit_connection_timeout_secs: None,
            smtp: None,
            alert_groups: None,
            http_version: HttpVersion::V1,
            manifests: None,
        }
    }
}

/// Validate logging
///
/// Logging is required before the raw_config is validated so it is
/// handled separately.
#[allow(deprecated)]
pub fn validate_logging(mut cfg: Configuration) -> Result<Configuration, Error> {
    if let Some(level) = cfg.log_level {
        eprintln!("level is deprecated, use logging instead");
        cfg.logging.level = level;
    }

    Ok(cfg)
}

/// Parse and validate a raw configuration
///
/// Tokens specified in Lorry's environment are prioritised over tokens
/// specified in the configuration.
#[allow(deprecated)]
pub fn verify_cfg(mut cfg: Configuration) -> Result<Configuration, Error> {
    // Set the absolute path to the credentials file
    if let Some(credential_configuration) = cfg.git_credentials_file {
        cfg.git_credentials_file = Some(std::path::absolute(credential_configuration.as_path())?);
    }

    if let Some(smtp_config) = cfg.smtp.as_mut() {
        if smtp_config.username.is_some() && smtp_config.password.is_none() {
            smtp_config.password = var("LORRY_SMTP_PASSWORD").ok();
        }
        if smtp_config.username.is_some() && smtp_config.password.is_none() {
            return Err(Error::RequiredValue(
                "SMTP password cannot be resolved".to_string(),
            ));
        };
        if smtp_config.base_url.is_none() {
            match &cfg.downstream {
                Downstream::Gitlab { hostname, .. } => {
                    smtp_config.base_url = Some(format!("http://{}", hostname))
                }
                Downstream::Local { base_dir: _ } => {
                    smtp_config.base_url = Some(format!("http://127.0.0.1:{}", cfg.port))
                }
            }
        }
    }

    // Populate downstream enum with deprecated fields
    cfg.downstream = match cfg.downstream {
        Downstream::Gitlab {
            hostname,
            username,
            insecure,
            gitlab_private_token,
            gitlab_private_token_file,
        } => Downstream::Gitlab {
            hostname: {
                if let Some(hostname) = &cfg.hostname {
                    tracing::warn!("hostname is deprecated, use downstream instead");
                    hostname.to_string()
                } else {
                    hostname
                }
            },
            username: {
                if let Some(username) = &cfg.username {
                    tracing::warn!("username is deprecated, use downstream instead");
                    Some(username.to_string())
                } else {
                    username
                }
            },
            insecure: {
                if let Some(insecure) = cfg.insecure {
                    tracing::warn!("insecure is deprecated, use downstream instead");
                    insecure
                } else {
                    insecure
                }
            },
            gitlab_private_token: {
                if let Some(gitlab_private_token) = &cfg.gitlab_private_token {
                    tracing::warn!("gitlab-private-token is deprecated, use downstream instead");
                    Some(gitlab_private_token.to_string())

                // Prefer env gitlab private token
                } else {
                    let env_gitlab_private_token = var("LORRY_GITLAB_PRIVATE_TOKEN").ok();
                    if let Some(token) = env_gitlab_private_token {
                        Some(token)
                    } else {
                        gitlab_private_token
                    }
                }
            },
            gitlab_private_token_file: {
                if let Some(gitlab_private_token_file) = &cfg.gitlab_private_token_file {
                    tracing::warn!(
                        "gitlab-private-token-file is deprecated, use downstream instead"
                    );
                    Some(std::path::absolute(gitlab_private_token_file.as_path())?)
                } else {
                    // If token file is found, use as absolute path
                    if let Some(token_file) = gitlab_private_token_file {
                        Some(std::path::absolute(token_file.as_path())?)
                    // None
                    } else {
                        gitlab_private_token_file
                    }
                }
            },
        },
        Downstream::Local { base_dir } => {
            // deprecated local downstream checks
            if cfg.maximum_redirects.is_some() {
                tracing::warn!(
                    "maximum-redirects: Raw files are not supported for local downstreams"
                );
            }
            if cfg.sha256sums_required.is_some() {
                tracing::warn!(
                    "sha256sums-required: Raw files are not supported for local downstreams"
                );
            }
            if cfg.hostname.is_some() {
                return Err(Error::ConflictingValue(
                    "both hostname and base-dir are set!".to_string(),
                ));
            }

            Downstream::Local {
                base_dir: std::path::absolute(base_dir.as_path())?,
            }
        }
    };

    cfg.config_source = match cfg.config_source {
        ConfigSource::Local {
            path,
            update_period,
        } => ConfigSource::Local {
            path: {
                if let Some(configuration_directory) = &cfg.configuration_directory {
                    tracing::warn!(
                        "configuration-directory is deprecated, use config-source instead"
                    );
                    configuration_directory.to_path_buf()
                } else {
                    path
                }
            },
            update_period: {
                if let Some(confgit_update_period) = &cfg.confgit_update_period {
                    tracing::warn!(
                        "confgit-update-period is deprecated, use config-source instead"
                    );
                    *confgit_update_period
                } else {
                    update_period
                }
            },
        },
        ConfigSource::Repository {
            url,
            branch,
            update_period,
            connection_timeout,
            confgit_token,
            confgit_token_file,
        } => {
            ConfigSource::Repository {
                url: {
                    if let Some(confgit_url) = &cfg.confgit_url {
                        tracing::warn!("confgit-url is deprecated, use config-source instead");
                        confgit_url.to_string()
                    } else {
                        url
                    }
                },
                branch: {
                    if let Some(confgit_branch) = &cfg.confgit_branch {
                        tracing::warn!("confgit-branch is deprecated, use config-source instead");
                        confgit_branch.to_string()
                    } else {
                        branch
                    }
                },
                update_period: {
                    if let Some(confgit_update_period) = cfg.confgit_update_period {
                        tracing::warn!(
                            "confgit-update-period is deprecated, use config-source instead"
                        );
                        confgit_update_period
                    } else {
                        update_period
                    }
                },
                connection_timeout: {
                    if let Some(confgit_connection_timeout) = cfg.confgit_connection_timeout_secs {
                        tracing::warn!("confgit-connection-timeout-secs is deprecated, use config-source instead");
                        confgit_connection_timeout
                    } else {
                        connection_timeout
                    }
                },
                confgit_token: {
                    if let Some(gitlab_private_confgit_token) = &cfg.gitlab_private_confgit_token {
                        tracing::warn!(
                            "gitlab-private-confgit-token is deprecated, use config-source instead"
                        );
                        Some(gitlab_private_confgit_token.to_string())
                    } else {
                        let gitlab_private_confgit_token =
                            var("LORRY_GITLAB_PRIVATE_CONFGIT_TOKEN").ok();
                        if gitlab_private_confgit_token.is_some() {
                            gitlab_private_confgit_token
                        } else {
                            confgit_token
                        }
                    }
                },
                confgit_token_file: {
                    if let Some(gitlab_private_confgit_token_file) =
                        &cfg.gitlab_private_confgit_token_file
                    {
                        tracing::warn!("gitlab-private-confgit-token-file is deprecated, use config-source instead");
                        Some(std::path::absolute(
                            gitlab_private_confgit_token_file.as_path(),
                        )?)
                    } else if let Some(token_file) = confgit_token_file {
                        Some(std::path::absolute(token_file.as_path())?)
                    } else {
                        confgit_token_file
                    }
                },
            }
        }
    };

    // deprecated GitConfig checks
    if let Some(askpass_program) = &cfg.askpass_program {
        tracing::warn!("askpass-program is deprecated, use git-config instead");
        cfg.git_config.askpass_program = askpass_program.to_path_buf();
    }

    // Read from path first, otherwise take it from the working directory
    if let Some(program) = get_program(cfg.git_config.askpass_program.as_path()) {
        cfg.git_config.askpass_program = program
    } else {
        cfg.git_config.askpass_program =
            std::path::absolute(cfg.git_config.askpass_program.as_path())?;
    }

    if let Some(git_config_path) = &cfg.git_config_path {
        tracing::warn!("git-config-path is deprecated, use git-config instead");
        cfg.git_config.path = git_config_path.to_path_buf();
    }

    // Resolve the absolute path of the global git config file
    cfg.git_config.path = std::path::absolute(cfg.git_config.path.as_path())?;

    if let Some(git_credentials_file) = &cfg.git_credentials_file {
        tracing::warn!("git-credentials-file is deprecated, use git-config instead");
        cfg.git_config.credentials_file = Some(git_credentials_file.to_path_buf());
    }

    if let Some(email) = &cfg.email {
        tracing::warn!("gitconfig email is deprecated, use git-config instead");
        cfg.git_config.email = email.to_string();
    }

    // deprecated config checks
    if let Some(configuration_directory) = &cfg.configuration_directory {
        tracing::warn!("configuration-directory is deprecated, use source instead");
        cfg.config_source = ConfigSource::Local {
            path: configuration_directory.clone(),
            update_period: cfg
                .confgit_update_period
                .unwrap_or(duration(DEFAULT_CONFIG_UPDATE_PERIOD).unwrap()),
        }
    };

    // downstream enum token checks
    match &cfg.downstream {
        Downstream::Gitlab {
            username,
            gitlab_private_token,
            gitlab_private_token_file,
            ..
        } => {
            if gitlab_private_token.is_none() && gitlab_private_token_file.is_none() {
                return Err(Error::RequiredValue(
                    "gitlab-private-token or gitlab-private-token-file".to_string(),
                ));
            }

            if gitlab_private_token.is_some() && gitlab_private_token_file.is_some() {
                tracing::warn!("both token and token file are set!");
            }

            // You cannot specify a private token without a username
            if gitlab_private_token
                .as_ref()
                .is_some_and(|_| username.is_none())
                || gitlab_private_token_file
                    .as_ref()
                    .is_some_and(|_| username.is_none())
            {
                return Err(Error::RequiredValue(
                    "missing username since private token is provided".to_string(),
                ));
            }
        }
        Downstream::Local { .. } => {
            // if you are using a remote lorry configuration no gitlab token
            // will be specified - confgit token is required.
            // TODO: Add a field on config-source to allow the user to specify
            // Insecure settings for specifically remote configuration files
            if let ConfigSource::Repository {
                confgit_token,
                confgit_token_file,
                ..
            } = &cfg.config_source
            {
                if confgit_token.is_none() && confgit_token_file.is_none() {
                    return Err(Error::RequiredValue(
            "gitlab-private-confgit-token or gitlab-private-confgit-token are not provided"
                .to_string(),
                    ));
                }
            }
        }
    };

    Ok(cfg)
}

/// Load the raw Lorry TOML config at the specified path
///
/// Parses the toml and causes Lorry to panic if there are any errors during
/// serialization.
pub fn load_raw(path: &Path) -> Result<Configuration, Error> {
    let cfg_str = read_to_string(path)?;
    let cfg_raw = toml::from_str(&cfg_str)?;
    Ok(cfg_raw)
}

/// Lookup a program from the current PATH
fn get_program(name: &Path) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .filter_map(|dir| {
                let full_path = dir.join(name);
                if full_path.is_file() {
                    Some(full_path)
                } else {
                    None
                }
            })
            .next()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const EXAMPLE_CONFIG: &str = include_str!("../../lorry.example.toml");

    // Test that the raw config can be serialized into Configuration and that
    // it can be validated.
    #[test]
    fn config_controller_parse() {
        let config = r#"
            statedb = "/db/go/here"
            log-level = "debug"
            sha256sums-required = true
            port = 20
            [downstream]
            kind = "gitlab"
            hostname = "http://localhost:9999"
            username = "oauth2"
            insecure-http = false
            private-token = "super-secret-token"

            [config-source]
            kind = "repository"
            url = "/come/git/your/config"
            branch = "hi/im/a/branch"
            update-period = "PT30H"
            connection-timeout = "PT5S"
            confgit-token = "yet-another-token"
        "#;

        let mut raw_config = toml::from_str(config).unwrap();
        raw_config = validate_logging(raw_config).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        assert_eq!(config.state_db, "/db/go/here".to_string());
        match config.config_source {
            ConfigSource::Local {
                path: _,
                update_period: _,
            } => panic!("Wrong config source"),
            ConfigSource::Repository {
                url,
                branch,
                update_period,
                connection_timeout,
                confgit_token,
                confgit_token_file,
            } => {
                assert_eq!(url, "/come/git/your/config".to_string());
                assert_eq!(update_period, "PT30H".parse().unwrap());
                assert_eq!(branch, "hi/im/a/branch".to_string());
                assert_eq!(connection_timeout, "PT5S".parse().unwrap());
                assert_eq!(confgit_token, Some("yet-another-token".to_string()));
                assert_eq!(confgit_token_file, None);
            }
        }

        assert_eq!(config.port, 20);
        assert_eq!(config.logging.level, Level::DEBUG);
        assert_eq!(config.http_version, HttpVersion::V1);
        match config.downstream {
            Downstream::Gitlab {
                hostname,
                username,
                insecure,
                ..
            } => {
                assert_eq!(hostname, "http://localhost:9999");
                assert!(!insecure);
                assert_eq!(username, Some("oauth2".to_string()))
            }
            Downstream::Local { .. } => panic!("Wrong downstream"),
        }
    }

    // Test that configuration for a local downstream can be serialized
    // and validated.
    #[test]
    fn config_controller_parse_local() {
        let config = r#"
            statedb = "/db/go/here"
            log-level = "info"
            gitlab-private-confgit-token = "the-best-token"
            port = 20
            [downstream]
            kind = "local"
            base-dir = "/foo/bar"

            [config-source]
            kind = "repository"
            url = "/come/git/your/config"
            branch = "hi/im/a/branch"
            connection-timeout = "PT5S"
            update-period = "PT30H"
        "#;

        let raw_config = toml::from_str(config).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        match config.downstream {
            Downstream::Local { base_dir } => {
                assert_eq!(base_dir, PathBuf::from("/foo/bar"));
            }
            _ => panic!("Wrong downstream"),
        }
    }

    // Test `lorry.example.toml`
    #[test]
    fn test_example_config() {
        // ensure that the example configuration shipped with Lorry is valid
        std::env::set_var("LORRY_GITLAB_PRIVATE_TOKEN", "supersecuretoken");
        verify_cfg(toml::from_str(EXAMPLE_CONFIG).unwrap()).unwrap();
    }
}
