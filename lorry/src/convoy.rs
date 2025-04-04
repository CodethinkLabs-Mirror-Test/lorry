//! A Convoy is a group of Lorries.
//!
//! A convoy represents a user-configured group of "lorries", where each "lorry"
//! is a group of mirrorable resources.  IF we think in terms of configuration,
//! a Lorry would be a single entry in a `lorry-controller.conf` file, and a
//! Convoy would be the full contents of the `lorry-controller.conf`.  A Convoy
//! therefore represents an entire repository or directory full of configuration.

use crate::comms::{self, LorryPath};
use std::path::PathBuf;
use std::time::Duration;
use std::{collections::BTreeMap, path::Path};
use workerlib::lorry_specs::LorrySpec;

use serde::{Deserialize, Serialize};

/// A Convoy is a full group of Lorries
pub type Convoy = Vec<(ConvoyEntry, BTreeMap<LorryPath, LorrySpec>)>;

/// Error type for possible errors during the loading of a convoy from configuration
#[derive(thiserror::Error, Debug)]
pub enum LoadConvoyError {
    #[error("No valid configuration file found in {0}")]
    ConfigNotFound(PathBuf),

    #[error("IO error for file {0:?}: {1}")]
    IOError(PathBuf, std::io::Error),

    #[error("Glob Error: {0}")]
    Glob(#[from] glob::GlobError),

    #[error("Glob Pattern Invalid: {0}")]
    GlobPattern(#[from] glob::PatternError),

    #[error("Failed to parse specs in {0}: {1}")]
    SpecParse(PathBuf, serde_yaml::Error),

    #[error("Failed to parse convoy configuration in {0}: {1}")]
    ConvoyParse(PathBuf, serde_yaml::Error),
}

/// Wrapper to distinguish between types of "Lorry".
///
/// This interprets the "type" field and selects the appropriate underlying
/// configuration type.
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type")]
pub enum ConvoyEntry {
    #[serde(rename = "lorries")]
    Lorry(LorryConfig),
}

/// Configuration of a single Lorry, which is a group of mirrorable resources
/// that are copied on a shared cadence from their upstreams into the same prefix
/// downstream.
#[derive(Debug, Clone, Serialize, Deserialize)]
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

    /// Whether to enable LFS for the configured repositories
    pub lfs: Option<bool>,
}

impl LorryConfig {
    /// Resolve the config into a set of lorry paths and specifications, relative
    /// to the passed root_directory.
    pub fn resolve(
        &self,
        root_directory: &Path,
    ) -> Result<BTreeMap<LorryPath, LorrySpec>, LoadConvoyError> {
        let config_dir = root_directory.to_str().unwrap().to_string();

        let mut specs: BTreeMap<LorryPath, LorrySpec> = BTreeMap::new();
        for pattern in self.globs.iter() {
            let target_glob = format!("{}/{}", config_dir, pattern);
            let spec_files = glob::glob(&target_glob)?;
            for file in spec_files {
                let path = file?;
                let raw_spec = std::fs::read_to_string(path.as_path())
                    .map_err(|e| LoadConvoyError::IOError(path.to_path_buf(), e))?;

                let spec = serde_yaml::from_str::<BTreeMap<LorryPath, LorrySpec>>(&raw_spec)
                    .map_err(|e| LoadConvoyError::SpecParse(path.to_path_buf(), e))?
                    // Inherit parent values for lfs if unset
                    .into_iter()
                    .map(|(key, value)| match value {
                        LorrySpec::Git(git) => {
                            let mut new = git;
                            if new.lfs.is_none() {
                                new.lfs = self.lfs
                            }
                            (key, LorrySpec::Git(new))
                        }
                        _ => (key, value),
                    })
                    .collect::<BTreeMap<LorryPath, LorrySpec>>();
                specs.extend(spec);
            }
        }
        Ok(specs)
    }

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

/// List of filenames that will be checked for convoy configuration
const CONVOY_FILENAMES: [&str; 8] = [
    "lorry-convoy.conf",
    "lorry-convoy.json",
    "lorry-convoy.yaml",
    "lorry-convoy.yml",
    "lorry-controller.conf",
    "lorry-controller.json",
    "lorry-controller.yaml",
    "lorry-controller.yml",
];

/// Find a configuration file for a convoy in `root_directory`, load it and any
/// spec files.
pub fn load_convoy(root_directory: &Path) -> Result<Convoy, LoadConvoyError> {
    tracing::info!("Trying to read configuration from {:?}", root_directory);

    // 1. Find a convoy file
    let loaded = CONVOY_FILENAMES.iter().find_map(|name| {
        let cfg_path = root_directory.join(name);
        tracing::info!("Trying to read {:?}", cfg_path);
        if let Ok(content) = std::fs::read_to_string(&cfg_path) {
            Some((cfg_path, content))
        } else {
            None
        }
    });

    // 2. Parse the convoy file
    let entries = if let Some((cfg_path, content)) = loaded {
        match serde_yaml::from_str::<Vec<ConvoyEntry>>(&content) {
            Ok(items) => items,
            Err(err) => {
                tracing::info!("Error parsing configuration: {}", err);
                return Err(LoadConvoyError::ConvoyParse(cfg_path, err));
            }
        }
    } else {
        tracing::error!("Failed to load Lorry configuration");
        return Err(LoadConvoyError::ConfigNotFound(
            root_directory.to_path_buf(),
        ));
    };

    // 3. Resolve all entries
    entries
        .into_iter()
        .map(|entry| match &entry {
            ConvoyEntry::Lorry(lorry) => match lorry.resolve(root_directory) {
                Ok(resolved) => Ok((entry, resolved)),
                Err(e) => Err(e),
            },
        })
        .collect()
}

/// Get a list of all lorry specs (read, mirrorable resources) suitable for
/// passing into the Database.  Each entry is the configuration for the Lorry,
/// the target path for the resource, and the serialised configuration of the
/// resource.
pub fn convoy_lorries(convoy: Convoy) -> Vec<(LorryConfig, LorryPath, String)> {
    convoy
        .iter()
        .flat_map(|(entry, lorries)| match entry {
            ConvoyEntry::Lorry(lorry) => {
                lorries.iter().map(|(path, spec)| {
                    // Expected format is to have the _full_ path
                    let full_path = LorryPath::new(format!("{}/{}", &lorry.prefix, path));

                    // Text expected is the full YAML chunk loaded, which means
                    // including the path that's used as the key.  We need to
                    // construct said map.
                    let mut full_spec = BTreeMap::<LorryPath, LorrySpec>::new();
                    full_spec.insert(full_path.clone(), spec.clone());

                    // Unwrap is safe because we loaded this from valid YAML,
                    // and therefore we should have no issues dumping it.
                    let serialized = serde_yaml::to_string(&full_spec).unwrap();
                    (lorry.clone(), full_path, serialized)
                })
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::comms::LorryPath;
    use crate::convoy::ConvoyEntry;

    use super::*;
    use indoc::indoc;
    use std::fs::{remove_dir_all, write};
    use workerlib::LorrySpec;

    #[test]
    fn test_config_resolve() {
        let test_dir = tempfile::tempdir().unwrap();
        let test_dir_path = test_dir.path();

        write(
            Path::new(&test_dir_path).join(Path::new("lorry-controller.conf")),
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
                        "prefix": "lorry-mirrors/world",
                        "globs": [
                            "world.lorry"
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
        )
        .unwrap();

        write(
            Path::new(&test_dir_path).join(Path::new("hello.lorry")),
            indoc! {r#"
                raw-files1:
                    type: raw-file
                    urls:
                    - destination: hello/1.0 
                      url: https://example.org/hello-1.0.tar.xz
            "#},
        )
        .unwrap();

        write(
            Path::new(&test_dir_path).join(Path::new("world.lorry")),
            indoc! {r#"
                raw-files2:
                    type: raw-file
                    urls:
                    - destination: world/1.0 
                      url: https://example.org/world-1.0.tar.xz
            "#},
        )
        .unwrap();

        write(
            Path::new(&test_dir_path).join(Path::new("git.lorry")),
            indoc! {r#"
                git_mirror:
                    type: git
                    url: https://some.url
                    lfs: true
            "#},
        )
        .unwrap();

        let convoy = load_convoy(Path::new(&test_dir_path)).unwrap();
        assert!(convoy.len() == 3);

        let first = convoy.first().unwrap();
        let raw_files1 = first.1.get(&LorryPath::from("raw-files1")).unwrap();
        match raw_files1 {
            LorrySpec::RawFiles(files) => {
                let file_spec = files.urls.first().unwrap();
                assert!(file_spec.url.to_string() == "https://example.org/hello-1.0.tar.xz")
            }
            _ => panic!("wrong lorry spec type"),
        }

        let git_mirror = &convoy[2];
        match &git_mirror.0 {
            ConvoyEntry::Lorry(spec) => assert!(spec
                .lfs
                .expect("failed to detect that lfs was specified in lorry-controller.conf")),
        };
        match git_mirror.1.get(&LorryPath::from("git_mirror")).unwrap() {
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
        let test_dir = tempfile::tempdir().unwrap();
        let test_dir_path = test_dir.path();

        write(
            Path::new(&test_dir_path).join(Path::new("lorry-controller.conf")),
            indoc! {r#"
                [
                    {
                        "type": "lorries",
                        "interval": "PT1H",
                        "timeout": "PT1H",
                        "prefix": "lorry-mirrors/hello",
                        "globs": [
                            "lfs.lorry"
                        ],
                        "lfs": true
                    },
                    {
                        "type": "lorries",
                        "interval": "PT1M",
                        "timeout": "PT1H",
                        "prefix": "lorry-mirrors/world",
                        "globs": [
                            "nolfs.lorry"
                        ],
                        "lfs": false
                    }
                ]
            "#},
        )
        .unwrap();

        write(
            Path::new(&test_dir_path).join(Path::new("lfs.lorry")),
            indoc! {r#"
                lfs:
                    type: git
                    url: https://lfs.example.com
                    lfs: true
                nolfs:
                    type: git
                    url: https://nolfs.example.com
                    lfs: false
                defaultlfs:
                    type: git
                    url: https://default.example.com
            "#},
        )
        .unwrap();

        write(
            Path::new(&test_dir_path).join(Path::new("nolfs.lorry")),
            indoc! {r#"
                lfs:
                    type: git
                    url: https://lfs.example.com
                    lfs: true
                nolfs:
                    type: git
                    url: https://nolfs.example.com
                    lfs: false
                defaultlfs:
                    type: git
                    url: https://default.example.com
            "#},
        )
        .unwrap();

        let convoy = load_convoy(&test_dir_path).unwrap();
        assert_eq!(convoy.len(), 2);

        // Test as expected when we set lfs in the convoy entry
        let lfs = &convoy[0];
        let ConvoyEntry::Lorry(lfs_config) = &lfs.0;
        assert_eq!(lfs_config.lfs, Some(true));
        match lfs.1.get(&LorryPath::from("lfs")).unwrap() {
            LorrySpec::Git(explicit) => {
                assert_eq!(explicit.lfs, Some(true), "Global: true, Local: true")
            }
            _ => panic!("Unexpected lorry spec"),
        }
        match lfs.1.get(&LorryPath::from("nolfs")).unwrap() {
            LorrySpec::Git(explicit) => {
                assert_eq!(explicit.lfs, Some(false), "Global: true, Local: false")
            }
            _ => panic!("Unexpected lorry spec"),
        }
        match lfs.1.get(&LorryPath::from("defaultlfs")).unwrap() {
            LorrySpec::Git(explicit) => {
                assert_eq!(explicit.lfs, Some(true), "Global: true, Local: -")
            }
            _ => panic!("Unexpected lorry spec"),
        }

        // Test as expected when we set no lfs in the convoy entry
        let nolfs = &convoy[1];
        let ConvoyEntry::Lorry(nolfs_config) = &nolfs.0;
        assert_eq!(nolfs_config.lfs, Some(false));
        match nolfs.1.get(&LorryPath::from("lfs")).unwrap() {
            LorrySpec::Git(explicit) => {
                assert_eq!(explicit.lfs, Some(true), "Global: true, Local: true")
            }
            _ => panic!("Unexpected lorry spec"),
        }
        match nolfs.1.get(&LorryPath::from("nolfs")).unwrap() {
            LorrySpec::Git(explicit) => {
                assert_eq!(explicit.lfs, Some(false), "Global: true, Local: false")
            }
            _ => panic!("Unexpected lorry spec"),
        }
        match nolfs.1.get(&LorryPath::from("defaultlfs")).unwrap() {
            LorrySpec::Git(explicit) => {
                assert_eq!(explicit.lfs, Some(false), "Global: true, Local: -")
            }
            _ => panic!("Unexpected lorry spec"),
        }
    }
}
