//!
//! Config for the overall Lorry programme (not individual Lorries)
//!

use crate::downstream::Visibility;
use iso8601::{duration, Duration};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use serde::Deserialize;
use serde_with::{serde_as, DisplayFromStr};
use std::fmt;
use std::fs::read_to_string;
use std::io::Error as IoError;
use std::path::{Path, PathBuf};
use thiserror::Error;
use toml::de::Error as SerializationError;
use tracing::Level;
use url::Url;

// const DEFAULT_CONFIG_UPDATE_PERIOD: &str = "PT2M";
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
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum TokenSource {
    #[serde(rename = "private-token")]
    Token(String),
    #[serde(rename = "private-token-file")]
    File(PathBuf),
}

impl From<TokenSource> for ConfgitTokenSource {
    fn from(value: TokenSource) -> Self {
        match value {
            TokenSource::Token(t) => ConfgitTokenSource::Token(t),
            TokenSource::File(path_buf) => ConfgitTokenSource::File(path_buf),
        }
    }
}

#[cfg(feature = "github")]
impl From<GitHubTokenSource> for Option<ConfgitTokenSource> {
    fn from(value: GitHubTokenSource) -> Self {
        match value {
            GitHubTokenSource::TokenSource { username: _, token } => token.map(|a| a.into()),
            GitHubTokenSource::GitHubAppAuth { inner } => {
                Some(ConfgitTokenSource::GitHubAppAuth(inner))
            }
        }
    }
}

fn de_token<'de, D>(d: D) -> Result<Option<TokenSource>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // if we failed to find any of the variants, then none were set, so return None
    Ok(TokenSource::deserialize(d).ok())
}

fn de_confgit_token<'de, D>(d: D) -> Result<Option<ConfgitTokenSource>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // if we failed to find any of the variants, then none were set, so return None
    Ok(ConfgitTokenSource::deserialize(d).ok())
}

// Gets around the orphan rule so we can implement `prefer` on Option<TokenSource>
pub(crate) trait Prefer {
    fn prefer(self, env_var: &str) -> Result<TokenSource, ()>;
}

impl Prefer for Option<TokenSource> {
    /// Prefer an environment variable to the value in this TokenSource, if any.
    fn prefer(self, env_var: &str) -> Result<TokenSource, ()> {
        let env_private_token = std::env::var(env_var).ok();
        if let Some(token) = env_private_token {
            Ok(TokenSource::Token(token))
        } else if let Some(t) = self {
            Ok(t)
        } else {
            Err(())
        }
    }
}

// Exists to allow for the slightly different names used in confgit
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(untagged)]
#[serde(rename_all = "kebab-case")]
pub enum ConfgitTokenSource {
    #[serde(rename = "confgit-token")]
    Token(String),
    #[serde(rename = "confgit-token-file")]
    File(PathBuf),

    #[cfg(feature = "github")]
    #[serde(rename_all = "kebab-case")]
    GitHubAppAuth(GitHubAppAuth),
}
#[cfg(feature = "github")]
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GitHubAppAuth {
    pub app_id: u64,
    pub private_key_file: PathBuf,
}

impl TokenSource {
    // Get the actual token this `TokenSource` represents.
    pub async fn extract_async(self) -> Result<String, tokio::io::Error> {
        match self {
            TokenSource::Token(t) => Ok(t),
            TokenSource::File(p) => tokio::fs::read_to_string(p)
                .await
                .map(|s| s.trim().to_owned()),
        }
    }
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
#[serde(deny_unknown_fields)]
pub enum Downstream {
    /// Gitlab downstream host
    Gitlab {
        hostname: String,
        username: Option<String>,
        #[serde(rename = "insecure-http")]
        #[serde(default = "Downstream::insecure")]
        insecure: bool,
        #[serde(flatten)]
        private_token: Option<TokenSource>,
    },

    #[cfg(feature = "github")]
    /// GitHub downstream host
    #[serde(rename = "github")]
    GitHub {
        #[serde(flatten)]
        auth_method: GitHubTokenSource,

        #[serde(rename = "private-repo")]
        private_repo: Option<bool>,
    },
    /// Local downstream host
    Local {
        /// Directory to store mirrors to on disk
        #[serde(rename = "base-dir")]
        base_dir: PathBuf,
    },
}

#[cfg(feature = "github")]
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
#[serde(rename_all = "kebab-case")]
pub enum GitHubTokenSource {
    #[serde(rename = "kebab-case")]
    TokenSource {
        username: String,

        #[serde(flatten)]
        token: Option<TokenSource>,
    },
    #[serde(rename = "kebab-case")]
    GitHubAppAuth {
        #[serde(flatten)]
        inner: GitHubAppAuth,
    },
}

impl Downstream {
    fn insecure() -> bool {
        DEFAULT_INSECURE_HTTP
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
#[serde(deny_unknown_fields)]
pub struct Clone {
    /// Tool to use to accomplish mirroring the remote, can be libgit2 or
    /// the native git binary. Each option has different performance and
    /// security implications.
    pub engine: CloneEngine,
    /// Number of threads to use for cloning, this setting only affects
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

/// Batching mode for email notifications
///
/// # Arguments
///
/// * None: Send individual emails for each notification
/// * PerGroup: Batch notifications by alert group (original batching behavior)
/// * PerForge: Batch notifications by forge hostname within each alert group
#[derive(Default, Debug, Deserialize, Copy, Clone)]
pub enum BatchingMode {
    /// Send individual emails for each notification
    #[default]
    None,
    /// Batch notifications by alert group (original batching behavior)
    PerGroup,
    /// Batch notifications by forge hostname within each alert group
    PerForge,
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
#[serde(deny_unknown_fields)]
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
    /// Batching mode for notifications
    #[serde(default)]
    pub batching: BatchingMode,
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
#[serde(deny_unknown_fields)]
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
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind")]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "kebab-case")]
pub enum ConfigSource {
    /// Pull configuration from disk
    #[serde(rename_all = "kebab-case")]
    Local {
        /// Path to load configuration files from
        path: PathBuf,
    },
    /// Pull configuration from a remote Git repository
    #[serde(rename_all = "kebab-case")]
    Repository {
        /// Remote URL to clone the remote Git repository from
        url: Url,
        /// Git branch to checkout after updates
        #[serde(default = "ConfigSource::branch")]
        branch: String,
        /// The timeout period Lorry will attempt to connect to a remote
        #[serde(default = "ConfigSource::connection_timeout")]
        connection_timeout: Duration,

        #[serde(flatten)]
        #[serde(deserialize_with = "de_confgit_token")]
        confgit_token: Option<ConfgitTokenSource>,
    },
}

impl ConfigSource {
    fn branch() -> String {
        DEFAULT_CONFIG_REMOTE_BRANCH.to_string()
    }

    fn connection_timeout() -> Duration {
        duration(DEFAULT_CONFIG_CONNECTION_TIMEOUT).unwrap()
    }
}

impl Default for ConfigSource {
    fn default() -> Self {
        Self::Local {
            path: PathBuf::from("config"),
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
#[serde(deny_unknown_fields)]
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

/// Root of Configuration for Lorry
#[serde_as]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(dead_code)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    /// The period between lorry's attempt to re-read the confgit
    ///
    /// Defaults to 2 minutes.
    ///
    /// Note, Lorry reads the confgit immediately at startup, regardless of the
    /// value set here.
    #[serde(default = "duration_2_mins")]
    pub configuration_update_period: Duration,

    /// Path to the state database. If there is no database at this path, one
    /// will be created.
    #[serde(rename = "statedb")]
    pub state_db: String,

    /// Settings for Lorry diagnostics
    #[serde(default)]
    pub logging: Logging,
    /// Port to listen on for incoming HTTP connections
    pub port: u16,

    #[serde(default = "default_downstream")]
    pub downstream: Downstream,

    /// Visibility of Git repository
    #[serde(default)]
    pub visibility: Visibility,

    /// Number of workers to spawn that a responsible for cloning repositories
    /// defaults to the number of CPUs that are available on your system.
    #[serde(default = "n_threads_default")]
    pub n_threads: usize,

    /// Maximum number of HTTP redirections to follow when downloading raw-files
    pub maximum_redirects: Option<u32>,

    /// Path to where Lorry's workspace is on disk
    #[serde(default = "workd")]
    pub working_area: PathBuf,

    /// Clone/fetch/remote related options.
    #[serde(default)]
    pub clone: Clone,

    /// Configure the user in automated commit messages
    #[serde(default)]
    pub git_config: GitConfig,

    /// When enabled any raw-file mirror without a sha256sum will cause the
    /// mirror operation to fail with a Sha256sumNotSpecified error.
    pub sha256sums_required: Option<bool>,

    /// The "depth" at which to expose namespaced metrics. Lorrys have a
    /// concatanated path name associated with them e.g. sources/github/fuu.
    /// Metrics are exposed via prometheus to based on this value so that
    /// "mirror owners" can be alerted when failures or miss-configurations
    /// occur in mirrors that they are responsible for.
    #[serde(default = "namespace_depth_default")]
    pub namespace_depth: usize,

    /// SMTP notification related options.
    pub smtp: Option<Smtp>,

    /// Specify alert recipients for mirrors.
    pub alert_groups: Option<Vec<AlertGroup>>,

    /// Version of HTTP used for git binary operations.
    #[serde(default = "httpv1")]
    pub http_version: HttpVersion,

    /// Source to load Lorry configuration from, either a directory or a git
    /// repository.
    pub config_source: Vec<ConfigSource>,
}

fn duration_2_mins() -> Duration {
    duration("PT2M").unwrap()
}

fn n_threads_default() -> usize {
    std::thread::available_parallelism().unwrap().get()
}

fn workd() -> PathBuf {
    PathBuf::from("workd")
}

fn namespace_depth_default() -> usize {
    4
}

fn httpv1() -> HttpVersion {
    HttpVersion::V1
}

fn default_downstream() -> Downstream {
    Downstream::Gitlab {
        hostname: String::from("localhost"),
        username: None,
        insecure: Downstream::insecure(),
        private_token: None,
    }
}

/// Parse and validate a raw configuration
///
/// Tokens specified in Lorry's environment are prioritised over tokens
/// specified in the configuration.
pub fn verify_cfg(mut cfg: Configuration) -> Result<Configuration, Error> {
    if let Some(smtp_config) = cfg.smtp.as_mut() {
        if smtp_config.username.is_some() {
            if let Ok(env_password) = std::env::var("LORRY_SMTP_PASSWORD") {
                smtp_config.password = Some(env_password);
            }
        }
        if smtp_config.username.is_some() && smtp_config.password.is_none() {
            return Err(Error::RequiredValue(
                "SMTP password cannot be resolved".to_string(),
            ));
        };
        if smtp_config.base_url.is_none() {
            match &cfg.downstream {
                Downstream::Gitlab { hostname, .. } => {
                    smtp_config.base_url = Some(format!("http://{hostname}"))
                }
                #[cfg(feature = "github")]
                Downstream::GitHub { .. } => {
                    smtp_config.base_url =
                        Some(format!("http://{}", crate::downstream::github::BASE_URL))
                }
                Downstream::Local { base_dir: _ } => {
                    smtp_config.base_url = Some(format!("http://127.0.0.1:{0}", cfg.port))
                }
            }
        }
    }

    // Validate each remote config has a valid token
    cfg.config_source.iter_mut().enumerate().try_for_each(
        |(idx, cfg_source)| match cfg_source {
            ConfigSource::Repository {
                url: _,
                branch: _,
                connection_timeout: _,
                ref mut confgit_token,
                ..
            } => {
                let env_name = if idx == 0 {
                    String::from("LORRY_GITLAB_PRIVATE_CONFGIT_TOKEN")
                } else {
                    format!("LORRY_GITLAB_PRIVATE_CONFGIT_TOKEN_{idx}")
                };

                match std::env::var(&env_name) {
                    Ok(token) => {
                        *confgit_token = Some(ConfgitTokenSource::Token(token));
                        Ok(())
                    }
                    Err(_) => {
                        // Assume confgit source is public or has been supplied by config, continue on.
                        Ok(())
                    }
                }
            }
            _ => Ok::<(), Error>(()),
        },
    )?;

    // Read from path first, otherwise take it from the working directory
    if let Some(program) = get_program(cfg.git_config.askpass_program.as_path()) {
        cfg.git_config.askpass_program = program
    } else {
        cfg.git_config.askpass_program =
            std::path::absolute(cfg.git_config.askpass_program.as_path())?;
    }

    // Resolve the absolute path of the global git config file
    cfg.git_config.path = std::path::absolute(cfg.git_config.path.as_path())?;
    // downstream enum token checks
    match &cfg.downstream {
        Downstream::Gitlab { username, .. } => {
            // You cannot specify a private token without a username
            if username.is_none() {
                return Err(Error::RequiredValue("username".to_string()));
            }
        }
        Downstream::Local { .. } => {}
        #[cfg(feature = "github")]
        Downstream::GitHub { .. } => {}
    };

    Ok(cfg)
}

fn deserialize_raw(input: &str) -> Result<Configuration, Error> {
    let cfg_raw: Configuration = toml::from_str(input)?;
    Ok(cfg_raw)
}

/// Load the raw Lorry TOML config at the specified path
///
/// Parses the toml and causes Lorry to panic if there are any errors during
/// serialization.
pub fn load_raw(path: &Path) -> Result<Configuration, Error> {
    let cfg_str = read_to_string(path)?;
    let cfg_raw = deserialize_raw(&cfg_str)?;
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

/// Convert a URL to a workspace name
pub fn make_workspace_name(input: &Url) -> String {
    format!(
        "{}:{}{}",
        input.host_str().unwrap_or(""),
        input
            .port()
            .map(|port| port.to_string())
            .unwrap_or_default(),
        input.path()
    )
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
            sha256sums-required = true
            port = 20
            configuration-update-period = "PT30H"

            [logging]
            level = "debug"

            [downstream]
            kind = "gitlab"
            hostname = "http://localhost:9999"
            username = "oauth2"
            insecure-http = false
            private-token = "super-secret-token"

            [[config-source]]
            kind = "repository"
            url = "http://localhost:9999/come/git/your/config"
            branch = "hi/im/a/branch"
            connection-timeout = "PT5S"
            confgit-token = "yet-another-token"
        "#;

        let raw_config = deserialize_raw(config).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        assert_eq!(config.state_db, "/db/go/here".to_string());
        let config_source = config.config_source.first().unwrap();
        match config_source {
            ConfigSource::Local { path: _ } => panic!("Wrong config source"),
            ConfigSource::Repository {
                url,
                branch,
                connection_timeout,
                confgit_token,
            } => {
                assert_eq!(*url.path(), "/come/git/your/config".to_string());
                assert_eq!(*branch, "hi/im/a/branch".to_string());
                assert_eq!(*connection_timeout, "PT5S".parse().unwrap());
                assert_eq!(
                    *confgit_token,
                    Some(ConfgitTokenSource::Token("yet-another-token".to_string()))
                );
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
                private_token,
            } => {
                assert_eq!(hostname, "http://localhost:9999");
                assert!(!insecure);
                assert_eq!(username, Some("oauth2".to_string()));
                assert_eq!(
                    private_token,
                    Some(TokenSource::Token("super-secret-token".to_string()))
                );
            }
            Downstream::Local { .. } => panic!("Wrong downstream"),

            #[cfg(feature = "github")]
            Downstream::GitHub { .. } => panic!("Wrong downstream"),
        }
    }

    // Test that configuration for a local downstream can be serialized
    // and validated.
    #[test]
    fn config_controller_parse_local() {
        let config = r#"
            statedb = "/db/go/here"
            port = 20
            configuration-update-period = "PT30H"
            
            [downstream]
            kind = "local"
            base-dir = "/foo/bar"

            [logging]
            level = "info"

            [[config-source]]
            kind = "repository"
            url = "http://localhost:9999/come/git/your/config"
            branch = "hi/im/a/branch"
            connection-timeout = "PT5S"
            confgit-token = 'hahasosecure'
        "#;

        let raw_config = deserialize_raw(config).unwrap();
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

    #[test]
    fn test_batching_mode_configuration() {
        let config_with_per_forge = r#"
            statedb = "/db/go/here"
            port = 20

            [downstream]
            kind = "gitlab"
            hostname = "localhost"
            username = "oauth2"
            private-token = "token"

            [smtp]
            endpoint = "127.0.0.1"
            port = 2525
            security = "None"
            from-address = "lorry@example.org"
            batching = "PerForge"

            [[config-source]]
            kind = "local"
            path = "./example"
        "#;

        let raw_config = deserialize_raw(config_with_per_forge).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        if let Some(smtp) = config.smtp {
            assert!(matches!(smtp.batching, BatchingMode::PerForge));
        } else {
            panic!("SMTP config should be present");
        }

        let config_with_none = r#"
            statedb = "/db/go/here"
            port = 20

            [downstream]
            kind = "gitlab"
            hostname = "localhost"
            username = "oauth2"
            private-token = "token"

            [smtp]
            endpoint = "127.0.0.1"
            port = 2525
            security = "None"
            from-address = "lorry@example.org"
            batching = "None"

            [[config-source]]
            kind = "local"
            path = "./example"
        "#;

        let raw_config = deserialize_raw(config_with_none).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        if let Some(smtp) = config.smtp {
            assert!(matches!(smtp.batching, BatchingMode::None));
        } else {
            panic!("SMTP config should be present");
        }
    }

    #[cfg(feature = "github")]
    #[test]
    fn github_token() {
        let config = r#"
            statedb = "/db/go/here"
            port = 20

            [logging]
            level = "info"

            [downstream]
            kind = "github"
            private-token = "token"
            username = "lorryapp"

            [[config-source]]
            kind = "local"
            path = "./example"

        "#;

        let raw_config = deserialize_raw(config).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        match config.downstream {
            Downstream::GitHub {
                private_repo: _,
                auth_method: app_auth,
            } => {
                assert_eq!(
                    app_auth,
                    (GitHubTokenSource::TokenSource {
                        username: "lorryapp".to_string(),
                        token: Some(TokenSource::Token("token".to_owned()))
                    })
                );
            }
            _ => panic!("Wrong downstream"),
        }
    }

    // Test that configuration for a GitHub App is accepted
    #[cfg(feature = "github")]
    #[test]
    fn github_app_token() {
        let config = r#"
            statedb = "/db/go/here"
            port = 20

            [logging]
            level = "info"

            [downstream]
            kind = "github"
            app-id = 12345
            private-key-file = "do/re/mi/fa/so/la/ti/do"

            [[config-source]]
            kind = "repository"
            url = "http://www.forge.url/confgit_repo"
            app-id = 12345
            private-key-file = "do/re/mi/fa/so/la/ti/do"

        "#;

        let raw_config = deserialize_raw(config).unwrap();
        let config = verify_cfg(raw_config).unwrap();

        match config.downstream {
            Downstream::GitHub {
                private_repo: _,
                auth_method,
            } => {
                let app_auth = super::GitHubAppAuth {
                    app_id: 12345,
                    private_key_file: "do/re/mi/fa/so/la/ti/do".into(),
                };

                assert_eq!(
                    auth_method,
                    (GitHubTokenSource::GitHubAppAuth {
                        inner: app_auth.clone()
                    })
                );
                assert_eq!(config.config_source.len(), 1);
                if let ConfigSource::Repository { confgit_token, .. } = &config.config_source[0] {
                    assert_eq!(
                        confgit_token,
                        &Some(ConfgitTokenSource::GitHubAppAuth(app_auth))
                    )
                } else {
                    panic!("Wrong config source")
                }
            }
            _ => panic!("Wrong downstream"),
        }
    }
}
