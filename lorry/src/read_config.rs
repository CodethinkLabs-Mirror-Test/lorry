//!
//! Configuration for Lorries (not the Lorry programme)
//!

use crate::comms::{self, LorryPath};
use crate::scheduler::ConfigReader;
use crate::state_db::StateDatabase;
use crate::url_builder::UrlBuilder;
use async_trait::async_trait;
use backoff::ExponentialBackoff;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;
use std::{
    fmt::Write,
    fs::read_to_string,
    path::{Path, PathBuf},
};
use tokio::process::Command;
use tracing::error;
use url::Url;
use workerlib::execute::{execute, CommandBuilder};
use workerlib::lorry_specs::{extract_lorry_specs, LorrySpec};
use workerlib::workspace::Workspace;

/// Lorry will attempt to read any of these file names and load the first one
/// that returns successfully.
const CONFIG_FILENAMES: [&str; 4] = [
    "lorry-controller.conf",
    "lorry-controller.json",
    "lorry-controller.yaml",
    "lorry-controller.yml",
];

/// Resolved Lorry configurations (loaded up related config files)
pub type Resolved = Vec<(Config, BTreeMap<String, LorrySpec>)>;

/// Errors that can be raised when loading Lorry config.  The config might be
/// local or remote.
#[derive(thiserror::Error, Debug)]
pub enum ReadConfigError {
    #[error("Glob Error: {0}")]
    Glob(#[from] glob::GlobError),
    #[error("Glob Pattern Invalid: {0}")]
    GlobPattern(#[from] glob::PatternError),
    #[error("IO error for file {0:?}: {1}")]
    IOError(PathBuf, std::io::Error),
    #[error("Failed to parse specs in {0}: {1}")]
    SpecParse(PathBuf, serde_yaml::Error),
    #[error("Failed to read config:\n{}", errors.iter().fold(String::new(), |mut acc, e| {let _ = writeln!(acc, "{e}"); acc}))]
    MultipleReadFails { errors: Vec<ReadConfigError> },
    #[error("DB transaction failed: {0}")]
    DBOperationFailed(#[from] sqlx::Error),
    #[error("Failed to setup configuration workspace: {0}")]
    Workspace(#[from] workerlib::workspace::Error),
    #[error("Failed to synchronize confgit: {0}")]
    Execute(#[from] workerlib::execute::Error),
    #[error("Failed to construct confgit url: {0}")]
    UrlBuilder(#[from] crate::url_builder::Error),
    #[error("No valid configuration file found in {0}")]
    ConfigNotFound(PathBuf),
}

// TODO: A future optimization should replace git commands here with libgit2
// since it has better security properties and cloning operations are cheap
// for a confgit repository given its limited size.
mod commands {
    use super::*;

    /// Fetch remote confgit
    pub struct FetchConfgit<'a> {
        pub target_url: &'a url::Url,
        pub git_config_path: &'a Path,
        pub branch_name: &'a str,
    }

    impl CommandBuilder for FetchConfgit<'_> {
        fn build(&self, current_dir: &Path) -> tokio::process::Command {
            let mut cmd = Command::new("git");
            let refspec = format!(
                "+refs/heads/{}:refs/heads/{}",
                self.branch_name, self.branch_name
            );
            cmd.current_dir(current_dir);
            cmd.envs([(
                workerlib::git_config::GIT_CONFIG_GLOBAL,
                self.git_config_path.to_string_lossy().as_ref(),
            )]);
            cmd.args([
                "fetch",
                "--prune",
                "--update-head-ok",
                self.target_url.as_ref(),
                &refspec,
            ]);
            cmd
        }
    }

    /// Reset remote confgit to a certain branch
    pub struct ResetHard<'a> {
        pub branch_name: &'a str,
        pub git_config_path: &'a Path,
    }

    impl CommandBuilder for ResetHard<'_> {
        fn build(&self, current_dir: &Path) -> tokio::process::Command {
            let mut cmd = Command::new("git");
            cmd.current_dir(current_dir);
            cmd.envs([(
                workerlib::git_config::GIT_CONFIG_GLOBAL,
                self.git_config_path.to_string_lossy().as_ref(),
            )]);
            cmd.args(["reset", "--hard", self.branch_name]);
            cmd
        }
    }

    /// Checkout desired confgit branch
    pub struct CheckoutBranch<'a> {
        pub branch_name: &'a str,
        pub git_config_path: &'a Path,
    }

    impl CommandBuilder for CheckoutBranch<'_> {
        fn build(&self, current_dir: &Path) -> tokio::process::Command {
            let mut cmd = Command::new("git");
            cmd.current_dir(current_dir);
            cmd.envs([(
                workerlib::git_config::GIT_CONFIG_GLOBAL,
                self.git_config_path.to_string_lossy().as_ref(),
            )]);
            cmd.args(["checkout", self.branch_name]);
            cmd
        }
    }
}

// TODO verify that we actually use other types, becuase looking at gnome it
// seems we don't
/// Configuration block contained in `lorry-controller.conf`, specifying a set
/// of mirrors and information about how to run them.
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type")]
pub enum Config {
    /// Block of configuration representing a Lorry serialized from
    ///
    /// ```yaml
    /// - type: lorries
    ///   interval: PT1M
    ///   timeout: PT1M
    ///   prefix: lorry
    ///   globs:
    ///     - lorry.yaml
    /// ```
    #[serde(rename = "lorries")]
    Lorries(LorryConfig),
}

/// Configuration block corresponding to a set of lorry mirrors.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LorryConfig {
    /// Controls how often should a Lorry be run. Is deserialised from an ISO
    /// 8601 duration string by [comms::deserialise_duration]
    #[serde(
        deserialize_with = "comms::deserialise_duration",
        serialize_with = "comms::serialise_duration"
    )]
    pub interval: Duration,
    /// Controls the interval at which Maitenance jobs are ran for matching
    /// Lorries. If the duration is not specified than a multiple of
    /// 10 * Interval is used to run maintenance.
    #[serde(
        default,
        deserialize_with = "comms::deserialise_duration_option",
        serialize_with = "comms::serialise_duration_option"
    )]
    pub maintenance: Option<Duration>,

    // TODO is this value even used anywhere?
    // If not, we should drop it from the DB too
    /// Controls how long a Lorry can run for before it's stopped. Is
    /// deserialised from an ISO 8601 duration string by [comms::deserialise_duration]
    #[serde(
        deserialize_with = "comms::deserialise_duration",
        serialize_with = "comms::serialise_duration"
    )]
    pub timeout: Duration,

    /// Used to create downstream store location.  In the case of GitLab, this
    /// is used to create the group/subgroup/subgroup/etc
    pub prefix: String,

    /// Globs specifying files in which individual lorry confiurations are
    /// found
    pub globs: Vec<String>,

    /// Large file storage enabled Lorry
    pub lfs: Option<bool>,
}

impl LorryConfig {
    /// Get group/subgroup/subgroup slug
    pub fn get_group_and_subgroups_slug(&self) -> String {
        self.prefix.clone()
    }
}

impl Default for LorryConfig {
    fn default() -> Self {
        let secs_in_day = 60 * 60 * 24;
        Self {
            interval: std::time::Duration::from_secs(secs_in_day),
            timeout: std::time::Duration::from_secs(secs_in_day),
            maintenance: None,
            prefix: String::default(),
            globs: Vec::default(),
            lfs: Option::default(),
        }
    }
}

/// ConfigSource is either a local file system path or a remote URL from which
/// Lorry uses git to clone remote configuration from.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum ConfigSource {
    /// Configuration from disk
    Local(PathBuf),

    /// Configuration from a remote git repository
    Remote {
        /// Path to the repository on the remote host
        repository_path: String,
        /// Lorry working area
        workspace: Workspace,
        /// Build url pointing to remote configuration
        builder: UrlBuilder,
        /// Path to git config
        global_git_config: PathBuf,
        /// Branch on remote to pull configuration from
        branch_name: String,
        /// Retry connection to remote for a configurable period
        connection_timeout: Duration,
    },
}

impl ConfigSource {
    /// Return the path containing Lorry configuration files
    pub fn path(&self) -> PathBuf {
        match self {
            ConfigSource::Local(path_buf) => path_buf.clone(),
            ConfigSource::Remote {
                workspace,
                repository_path: _,
                builder: _,
                global_git_config: _,
                branch_name: _,
                connection_timeout: _,
            } => workspace.repository_path(),
        }
    }

    /// Return Lorry config as [LorryConfig], path as [LorryPath] and specs for
    /// all lorries specified in the global configuration
    ///
    /// Additionally resolves and extracts all specs for each lorry, ordering
    /// specs by subpath alphabetically in ascending order.
    ///
    /// # Confgit
    /// ```yaml
    /// - type: lorries
    ///   interval: PT1M
    ///   timeout: PT1M
    ///   prefix: lorry
    ///   globs:
    ///     - lorry.yaml
    /// ```
    ///
    /// Next, Pull lorry spec from specified glob and resolve into [LorrySpec]
    ///
    /// # Spec
    ///
    /// ```yaml
    /// lorry:
    ///   type: git
    ///   url: https://gitlab.com/CodethinkLabs/lorry/lorry2.git
    ///   ref_patterns:
    ///     - 'ma*'
    ///     - 'refs/tags/*'
    /// ```
    ///
    /// Collect valid lorry entries into a vector of lorry config,
    /// lorry path and specs.
    pub fn resolve(&self) -> Result<Vec<(LorryConfig, LorryPath, String)>, ReadConfigError> {
        let conf_dir = self.path();
        let config_obj = read_config_file(conf_dir.as_path())?;

        let mut lorries_to_add: Vec<(LorryConfig, LorryPath, String)> = Vec::new();

        for section in config_obj {
            let Config::Lorries(section) = section;
            let (filenames, errors): (Vec<_>, Vec<_>) = section
                .globs
                .iter()
                .map(|i| conf_dir.join(i))
                .map(|s| glob::glob(s.to_str().expect("Path cannot be globbed over...")))
                .flat_map(|s| s.expect("globbing failed"))
                .partition(Result::is_ok);
            tracing::debug!("filenames: {:?}", filenames);
            tracing::debug!("failed to read files: {:?}", errors);
            // File names is safe to unwrap now due to partitioning above
            let filenames = filenames.into_iter().map(|f| f.unwrap()).collect();
            let mut lorry_specs = read_spec_files(filenames, section.lfs)?;
            tracing::debug!("read lorry specs: {:?}", lorry_specs);
            lorry_specs.sort_by(|(s1, _), (s2, _)| s1.cmp(s2));
            let to_add: Vec<(LorryConfig, LorryPath, String)> = lorry_specs
                .into_iter()
                .map(|(subpath, obj)| {
                    let path =
                        super::comms::LorryPath::new(format!("{}/{}", &section.prefix, subpath));
                    let spec = BTreeMap::from_iter([(path.to_string(), obj.clone())]);
                    let serialized = serde_yaml::to_string(&spec).unwrap();
                    (section.clone(), path.clone(), serialized)
                })
                .collect();
            lorries_to_add.extend(to_add);
        }

        Ok(lorries_to_add)
    }
}

/// DBConfigReader waits for new configuration to be loaded from the remote source
/// and then populates the database accordingly.
pub struct DBConfigReader {
    /// Interact with Lorry DB
    pub db: StateDatabase,
    /// Read configuration from source provided at an interval
    pub config: Vec<ConfigSource>,
}

impl DBConfigReader {
    /// Pull configuration from the local or remote configuration repository
    /// and update configuration based on it.
    ///
    /// # Configuration
    ///
    /// ```yaml
    /// - type: lorries
    ///   interval: PT1M
    ///   timeout: PT1M
    ///   prefix: lorry
    ///   globs:
    ///     - lorry.yaml
    /// ```
    pub async fn read_config(&self) -> Result<(), ReadConfigError> {
        let mut to_merge: Vec<Vec<(LorryConfig, LorryPath, String)>> = Vec::new();
        let start = std::time::SystemTime::now();
        for config_source in self.config.iter() {
            match config_source {
                ConfigSource::Local(_) => {}
                ConfigSource::Remote {
                    repository_path,
                    workspace,
                    builder,
                    global_git_config,
                    branch_name,
                    connection_timeout,
                } => {
                    let authenticated_url = builder.build(repository_path)?;
                    let backoff = ExponentialBackoff {
                        max_elapsed_time: Some(*connection_timeout),
                        ..Default::default()
                    };
                    backoff::future::retry(backoff.clone(), || async {
                        tracing::info!(
                            "Read configuration for {:?} seconds",
                            backoff.get_elapsed_time()
                        );
                        update_confgit(
                            workspace,
                            global_git_config.as_path(),
                            &authenticated_url,
                            branch_name,
                        )
                        .await?;
                        Ok(())
                    })
                    .await?
                }
            };
            let lorries_to_add = config_source.resolve()?;
            tracing::info!("Resolved {} lorries", lorries_to_add.len());
            to_merge.push(lorries_to_add);
        }
        let lorries_to_add: Vec<(LorryConfig, LorryPath, String)> =
            to_merge.iter().fold(Vec::default(), |mut accm, item| {
                accm.extend_from_slice(item.as_slice());
                accm
            });
        tracing::info!("Resolved {} lorries", lorries_to_add.len());
        self.db.update_lorries(lorries_to_add.as_slice()).await?;
        let elapsed = start.elapsed().unwrap();
        tracing::info!("Lorries took: {:?} to load into the database", elapsed);
        Ok(())
    }
}

#[async_trait]
impl ConfigReader for DBConfigReader {
    /// Read the configuration and record any changes.
    ///
    /// Remote configuration uses a configurable timeout period in case a
    /// connection to a remote is not immediately available and we do not
    /// want lorry to panic.
    async fn read(&self) -> Result<(), ReadConfigError> {
        self.read_config().await
    }
}

/// Attempt to extract configurations for many specific Lorries held in the
/// files passed in
///
/// Makes use of [get_valid_lorry_specs] to load each config file
///
/// # Configuration
///
/// ```yaml
/// lorry:
///   type: git
///   url: https://gitlab.com/CodethinkLabs/lorry/lorry2.git
///   ref_patterns:
///     - 'ma*'
///     - 'refs/tags/*'
///   ignore_patterns:
///     - 'refs/heads/ks/*'
/// ```
#[allow(deprecated)]
fn read_spec_files(
    filenames: Vec<PathBuf>,
    config_lfs: Option<bool>,
) -> Result<Vec<(String, LorrySpec)>, ReadConfigError> {
    let mut errors = vec![];
    let specs = filenames
        .into_iter()
        .filter_map(|filename| {
            tracing::debug!(
                "Reading .lorry file: {:?}",
                filename.canonicalize().expect("unwrap issue")
            );
            get_valid_lorry_specs(filename)
                .map_err(|e| errors.push(e))
                .ok()
        })
        .flat_map(|b| b.into_iter())
        .map(|(name, mut spec)| {
            if let LorrySpec::Git(ref mut single_lorry) = spec {
                if let Some(refspecs) = single_lorry.refspecs.as_ref() {
                    tracing::debug!("Deprecated refspecs field in use, use ref_patterns instead. This will be removed in a future version of Lorry");
                    single_lorry.ref_patterns = Some(refspecs.clone());
                }
                if single_lorry.lfs.is_none() {
                    single_lorry.lfs = config_lfs;
                }
            }
            (name, spec)
        })
        .collect();

    match errors.is_empty() {
        true => Ok(specs),
        false => Err(ReadConfigError::MultipleReadFails { errors }),
    }
}

/// Attempt to extract the configuration for a specific Lorry from the input
/// file path
fn get_valid_lorry_specs(
    filename: PathBuf,
) -> Result<BTreeMap<String, workerlib::LorrySpec>, ReadConfigError> {
    let s = std::fs::read_to_string(&filename)
        .map_err(|e| ReadConfigError::IOError(filename.clone(), e))?;
    workerlib::extract_lorry_specs(s).map_err(|e| ReadConfigError::SpecParse(filename, e))
}

/// Attempt to read the top level Lorry configuration files (not the
/// individual configuration files)
pub fn read_config_file(configuration_directory: &Path) -> Result<Vec<Config>, ReadConfigError> {
    tracing::info!(
        "Trying to read configuration from {:?}",
        configuration_directory
    );
    let loaded = CONFIG_FILENAMES.iter().find_map(|name| {
        let cfg_path = configuration_directory.join(name);
        tracing::info!("Trying to read {:?}", cfg_path);
        if let Ok(content) = std::fs::read_to_string(&cfg_path) {
            Some((cfg_path, content))
        } else {
            None
        }
    });
    if let Some((cfg_path, content)) = loaded {
        match serde_yaml::from_str::<Vec<Config>>(&content) {
            Ok(items) => Ok(items),
            Err(err) => {
                tracing::error!("Error parsing configuration: {}", err);
                Err(ReadConfigError::SpecParse(cfg_path, err))
            }
        }
    } else {
        tracing::error!("Failed to load Lorry configuration");
        Err(ReadConfigError::ConfigNotFound(
            configuration_directory.to_path_buf(),
        ))
    }
}

/// Resolve the global configuration into all its underlying Lorry specs
/// TODO: Deprecate this in favor of ConfigSource::Resolve
pub fn resolve(configuration_directory: &Path) -> Result<Resolved, ReadConfigError> {
    let config = read_config_file(configuration_directory)?;
    let mut results: Vec<(Config, BTreeMap<String, LorrySpec>)> = Vec::with_capacity(config.len());
    for cfg in config {
        let Config::Lorries(lorry_cfg) = cfg;
        let mut inner: BTreeMap<String, LorrySpec> = BTreeMap::new();
        for pattern in lorry_cfg.globs.iter() {
            let config_dir = configuration_directory.to_str().unwrap().to_string();
            let target_glob = format!("{config_dir}/{pattern}");
            let specs = glob::glob(&target_glob)?;
            for path in specs {
                let path = path?;
                let spec = read_to_string(path.as_path())
                    .map_err(|e| ReadConfigError::IOError(path.to_path_buf(), e))?;
                let lorry_spec = extract_lorry_specs(spec)
                    .map_err(|e| ReadConfigError::SpecParse(path.to_path_buf(), e))?;
                inner.extend(lorry_spec);
            }
        }
        results.push((Config::Lorries(lorry_cfg), inner));
    }
    Ok(results)
}

/// Fetch changes to the configuration from the remote
async fn update_confgit(
    workspace: &Workspace,
    git_config_path: &Path,
    authenticated_url: &Url,
    branch_name: &str,
) -> Result<(), ReadConfigError> {
    // fetch confgit source
    tracing::debug!("running FetchConfgit command");
    execute(
        &commands::FetchConfgit {
            target_url: authenticated_url,
            git_config_path,
            branch_name,
        },
        &workspace.repository_path(),
    )
    .await?;
    // checkout correct branch
    tracing::debug!("running CheckoutBranch command");
    execute(
        &commands::CheckoutBranch {
            branch_name,
            git_config_path,
        },
        &workspace.repository_path(),
    )
    .await?;

    // Reset working path
    tracing::debug!("running ResetHard command");
    execute(
        &commands::ResetHard {
            branch_name,
            git_config_path,
        },
        &workspace.repository_path(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state_db::init_and_migrate;

    use super::*;
    use indoc::indoc;
    use std::fs::{remove_dir_all, write};
    use std::io::Write;
    use tempfile::NamedTempFile;

    const LORRY_REPO_A_CONFIG: [(&str, &str); 3] = [
        (
            "lorry-controller.conf",
            indoc! {r#"
                [
                    {
                        "type": "lorries",
                        "interval": "PT1H",
                        "timeout": "PT1H",
                        "prefix": "lorry-mirrors/hello",
                        "globs": [
                            "hello.lorry"
                        ]
                    },
                    {
                        "type": "lorries",
                        "interval": "PT1M",
                        "timeout": "PT1H",
                        "prefix": "lorry-mirrors/git",
                        "globs": [
                            "git.lorry"
                        ],
                        "lfs": true
                    }
                ]
            "#},
        ),
        (
            "hello.lorry",
            indoc! {r#"
                raw-files1:
                    type: raw-file
                    urls:
                    - destination: hello/1.0 
                      url: https://example.org/hello-1.0.tar.xz
            "#},
        ),
        (
            "git.lorry",
            indoc! {r#"
                git_mirror:
                    type: git
                    url: https://some.url
                    lfs: true
            "#},
        ),
    ];

    const LORRY_REPO_B_CONFIG: [(&str, &str); 3] = [
        (
            "lorry-controller.conf",
            indoc! {r#"
                [
                    {
                        "type": "lorries",
                        "interval": "PT1H",
                        "timeout": "PT1H",
                        "prefix": "lorry-mirrors/hello",
                        "globs": [
                            "hello.lorry"
                        ]
                    },
                    {
                        "type": "lorries",
                        "interval": "PT1M",
                        "timeout": "PT1H",
                        "prefix": "lorry-mirrors/git",
                        "globs": [
                            "git.lorry"
                        ],
                        "lfs": true
                    }
                ]
            "#},
        ),
        // destination is updated to world/1.0
        (
            "hello.lorry",
            indoc! {r#"
                raw-files1:
                    type: raw-file
                    urls:
                    - destination: world/1.0 
                      url: https://example.org/hello-1.0.tar.xz
            "#},
        ),
        (
            "git.lorry",
            indoc! {r#"
                git_mirror:
                    type: git
                    url: https://some.url
                    lfs: true
            "#},
        ),
    ];

    fn init_test_config(test_dir_path: &Path, content: Vec<(&str, &str)>) {
        std::fs::create_dir_all(test_dir_path).unwrap();
        content.iter().for_each(|(filename, content)| {
            write(test_dir_path.join(Path::new(filename)), content).unwrap()
        });
    }

    #[tokio::test]
    async fn multisource_with_db() {
        let test_dir = tempfile::tempdir().unwrap();
        let test_dir_path = test_dir.path();

        let test_dir_a = test_dir_path.join(Path::new("test-a"));
        init_test_config(test_dir_a.as_path(), LORRY_REPO_A_CONFIG.to_vec());
        let test_dir_b = test_dir_path.join(Path::new("test-b"));
        init_test_config(test_dir_b.as_path(), LORRY_REPO_B_CONFIG.to_vec());

        let db_url = format!("sqlite:///{}/db.sqlite", test_dir_path.to_string_lossy());
        init_and_migrate(&db_url).await.unwrap();

        let db = StateDatabase::connect(&db_url, false).await.unwrap();
        let db_copy = db.clone();

        let config_reader = DBConfigReader {
            db,
            config: vec![
                ConfigSource::Local(test_dir_a),
                ConfigSource::Local(test_dir_b),
            ],
        };

        config_reader.read_config().await.unwrap();

        let all_lorries = db_copy.get_all_lorries_info().await.unwrap();
        assert!(all_lorries.len() == 2);
        let l1 = all_lorries.first().unwrap();
        assert!(l1.name == "lorry-mirrors/hello/raw-files1");
        match &l1.spec {
            LorrySpec::RawFiles(multiple_raw_files) => {
                // Second config spec overwrites the first config spec
                let first = multiple_raw_files.urls.first().unwrap();
                let first_path = first.destination.to_string();
                assert!(first_path == "world/1.0")
            }
            _ => unreachable!(),
        }
        let l2 = all_lorries.get(1).unwrap();
        assert!(l2.name == "lorry-mirrors/git/git_mirror");
    }

    #[test]
    fn test_config_resolve() {
        let test_dir = tempfile::tempdir().unwrap();
        let test_dir_path = test_dir.path();

        let git_config_path = test_dir_path.join("lorry.gitconfig");
        let git_config = workerlib::git_config::Config(git_config_path.clone());
        git_config
            .setup(
                ("Lorry", "Lorry@example.org"),
                1,
                false,
                None,
                Path::new("/dev/null"),
                None,
            )
            .unwrap();

        init_test_config(test_dir_path, LORRY_REPO_A_CONFIG.to_vec());

        let resolved_config = resolve(Path::new(&test_dir_path)).unwrap();
        assert!(resolved_config.len() == 2);

        let first = resolved_config.first().unwrap();
        let raw_files1 = first.1.get("raw-files1").unwrap();
        match raw_files1 {
            LorrySpec::RawFiles(files) => {
                let file_spec = files.urls.first().unwrap();
                assert!(file_spec.url.to_string() == "https://example.org/hello-1.0.tar.xz")
            }
            _ => panic!("wrong lorry spec type"),
        }

        let git_mirror = &resolved_config[1];
        match &git_mirror.0 {
            Config::Lorries(spec) => assert!(spec
                .lfs
                .expect("failed to detect that lfs was specified in lorry-controller.conf")),
        };
        match git_mirror.1.get("git_mirror").unwrap() {
            LorrySpec::Git(spec) => {
                assert!(spec
                    .lfs
                    .expect("failed to detect that lfs was specified in single lorry spec"));
            }
            _ => panic!("wrong lorry spec type"),
        }

        remove_dir_all(test_dir_path).unwrap()
    }

    /// Check that lfs option in single lorry specs takes precedence over the
    /// global config
    #[test]
    fn test_lfs_resolve() {
        let mut with_lfs = NamedTempFile::new().unwrap();
        with_lfs
            .write_all(indoc! {br#"
                with_lfs:
                    type: git
                    url: https://some.url
                    lfs: true
            "#})
            .unwrap();
        let with_lfs = with_lfs.path().to_owned();

        let mut without_lfs = NamedTempFile::new().unwrap();
        without_lfs
            .write_all(indoc! {br#"
                without_lfs:
                    type: git
                    url: https://some.url
            "#})
            .unwrap();
        let without_lfs = without_lfs.path().to_owned();

        let specs = read_spec_files(vec![with_lfs, without_lfs], Some(false)).unwrap();
        assert_eq!(specs.len(), 2);

        match &specs[0].1 {
            LorrySpec::Git(spec) => assert!(spec.lfs.unwrap()),
            _ => panic!("Wrong lorry spec"),
        };

        match &specs[1].1 {
            LorrySpec::Git(spec) => assert!(!spec.lfs.unwrap()),
            _ => panic!("Wrong lorry spec"),
        };
    }
}
