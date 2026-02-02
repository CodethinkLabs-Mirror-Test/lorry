//!
//! Lint, and get stats about, the Lorry config file(s)
//!
//! Examples of the config files are in `/lorry2/example/`
//!
//! Validating that the Lorry paths will be accpeted by the downstream Gitlab
//! is done here using the [validator] mod (it's also done at runtime)
//!
//! The [`Stats`] record how many Git repos & raw files are to be mirrored.
//!
//! The linting checks for duplicates in the config file

use crate::comms::LorryPath;
use crate::read_config::Config;
use crate::read_config::ReadConfigError;
use crate::validator;
use crate::validator::Validator;
use std::{collections::BTreeMap, fmt::Display, path::Path};
use url::Url;
use workerlib::LorrySpec;

/// Error occured while linting specs or Lorry configuration files
#[derive(thiserror::Error, Debug)]
pub enum LinterError {
    /// Indicates something went wrong loading the mirror specifications
    #[error("Configuration Error: {0}")]
    Config(#[from] ReadConfigError),

    /// Indicates the configuration has a raw file specified twice
    #[error("Duplicate Raw Files: {0}:\n{1:?}")]
    DuplicateRawFiles(Url, LorrySpec),

    /// Indicates the configuration has a git mirror specified twice
    #[error("Duplicate Git Mirror: {0}:\n{1:?}")]
    DuplicateGitMirrors(Url, LorrySpec),

    /// Indicates GitLab will reject the path
    #[error("GitLab Name Error: {0}")]
    GitLabName(validator::GitLabNameError),

    /// No ref-patterns are specified for a git mirror
    #[error("No Ref-Patterns Specified {0}")]
    RefPattern(Url, LorrySpec),
}

/// Configuration stats
///
/// Display the number of each mirror type when running Lorry is run to
/// validate.
#[derive(Default)]
pub struct Stats {
    /// The number of specification files (eg /example/lorry-controller.conf)
    spec_files: usize,

    /// The number of Git repos to mirror (eg /example/lorry.yaml)
    git_mirrors: usize,

    /// The number of raw files to mirror (eg /example/assets.yaml)
    raw_files: usize,
}

impl Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Spec File Count: {}", self.spec_files)?;
        writeln!(f, "Git Mirrors: {}", self.git_mirrors)?;
        write!(f, "Raw Files: {}", self.raw_files)?;
        Ok(())
    }
}

/// Lorry configuration linter
pub struct Linter<'a> {
    /// The path to the dir containing the config
    path: &'a Path,
}

impl<'a> Linter<'a> {
    /// New linter with a path to the config
    pub fn new(path: &'a Path) -> Linter<'a> {
        Self { path }
    }

    /// Immediately try to read config.  If we can't get all the underlying
    /// Lorry specs from the global configuration, return that error.
    /// Otherwise, count up the number of specification files, the number of
    /// target Git repos, and the number of raw files.
    pub fn stats(&self) -> Result<Stats, ReadConfigError> {
        let resolved = crate::read_config::resolve(self.path)?;
        Ok(resolved.iter().fold(Stats::default(), |mut accm, spec| {
            accm.spec_files = resolved.len();
            accm.raw_files += spec.1.iter().fold(0, |accm, (_, spec)| match spec {
                LorrySpec::RawFiles(entries) => accm + entries.urls.len(),
                _ => accm,
            });
            accm.git_mirrors += spec.1.iter().fold(0, |accm, (_, spec)| match spec {
                LorrySpec::Git(_) => accm + 1,
                _ => accm,
            });
            accm
        }))
    }

    /// Lint the Lorry2 config
    ///
    /// Check for duplicate Git mirrors or duplicate raw file mirrors specified
    /// in the Lorry config file
    ///
    /// Return whether it's a git or raw file duplicate, along with its URL.
    /// Do this for all duplicates in a single Vec()
    pub fn lint(&self) -> Result<(), Vec<LinterError>> {
        let mut git_mirrors_by_url: BTreeMap<Url, LorrySpec> = BTreeMap::new();
        let mut raw_files_by_url: BTreeMap<Url, LorrySpec> = BTreeMap::new();
        let mut linter_errors: Vec<LinterError> = Vec::new();
        let resolved = crate::read_config::resolve(self.path).map_err(|e| vec![e.into()])?;

        // Check the paths to be used by GitLab will be accepted
        let mut gitlab_name_errors: Vec<validator::GitLabNameError> = Vec::new();
        for (config, targets) in &resolved {
            let Config::Lorries(lorry_config) = config;

            // Create the full paths
            for project_name in targets.keys() {
                let path = LorryPath::new(format!(
                    "{}/{}",
                    lorry_config.get_group_and_subgroups_slug(),
                    project_name
                ));

                // Validate that the path will be accepted by downstream GitLab
                // Make a note of any the errors for use later
                if let Err(mut errors) = Validator::validate_gitlab_path(&path) {
                    gitlab_name_errors.append(&mut errors);
                };
            }
        }
        for error in gitlab_name_errors {
            linter_errors.push(LinterError::GitLabName(error));
        }

        // Other linting
        resolved.iter().for_each(|(_, specs)| {
            specs.values().for_each(|spec| match spec {
                workerlib::LorrySpec::Git(git_spec) => {
                    if let Some(other) =
                        git_mirrors_by_url.insert(git_spec.url.clone(), spec.clone())
                    {
                        linter_errors.push(LinterError::DuplicateGitMirrors(
                            git_spec.url.clone(),
                            other.clone(),
                        ))
                    }
                    if git_spec.ref_patterns.is_none() {
                        linter_errors
                            .push(LinterError::RefPattern(git_spec.url.clone(), spec.clone()))
                    }
                }
                workerlib::LorrySpec::RawFiles(raw_file_specs) => {
                    raw_file_specs.urls.iter().for_each(|raw_file_url| {
                        if let Some(other) =
                            raw_files_by_url.insert(raw_file_url.url.clone(), spec.clone())
                        {
                            linter_errors.push(LinterError::DuplicateRawFiles(
                                raw_file_url.url.clone(),
                                other.clone(),
                            ))
                        }
                    })
                }
            })
        });
        if linter_errors.is_empty() {
            Ok(())
        } else {
            Err(linter_errors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::write, path::Path};

    const TEST_CONFIG_CONTENTS: &str = r#"
[
    {
        "type": "lorries",
        "interval": "PT1H",
        "timeout": "PT1H",
        "prefix": "lorry-mirrors/hello",
        "globs": [
            "hello.lorry"
        ]
    }
]
"#;

    const TEST_LORRY_CONTENTS_OK: &str = r#"
raw-files1:
    type: raw-file
    urls:
    - destination: hello/1.0 
      url: https://example.org/hello-1.0.tar.xz
"#;

    const TEST_LORRY_DUPLICATE_RAW_FILES: &str = r#"
raw-files1:
    type: raw-file
    urls:
    - destination: hello/1.0 
      url: https://example.org/hello-1.0.tar.xz
raw-files2:
    type: raw-file
    urls:
    - destination: hello/2.0 
      url: https://example.org/hello-1.0.tar.xz
"#;

    const TEST_LORRY_DUPLICATE_GIT_MIRRORS: &str = r#"
git_mirror1:
    type: git
    url: https://some.url
    ref_patterns:
    - ma*
git_mirror2:
    type: git
    url: https://some.url
    ref_patterns:
    - ma*
"#;

    const TEST_LORRY_NO_REF_PATTERNS: &str = r#"
git_mirror1:
    type: git
    url: https://some.url
git_mirror2:
    type: git
    url: https://some.url
"#;

    #[test]
    fn test_linter_basic() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let config_path = temp_dir.path().join(Path::new("lorry-controller.conf"));
        write(config_path, TEST_CONFIG_CONTENTS).unwrap();
        let lorry_path = temp_dir.path().join(Path::new("hello.lorry"));
        let lorry_path = lorry_path.as_path();
        write(lorry_path, TEST_LORRY_CONTENTS_OK).unwrap();
        let linter = Linter::new(temp_dir.path());
        assert!(linter.lint().err().is_none());
        write(lorry_path, TEST_LORRY_DUPLICATE_RAW_FILES).unwrap();
        let error = linter.lint().err().unwrap();
        let first_error = error.first().unwrap();
        assert!(matches!(first_error, LinterError::DuplicateRawFiles(_, _)));
        write(lorry_path, TEST_LORRY_DUPLICATE_GIT_MIRRORS).unwrap();
        let error = linter.lint().err().unwrap();
        let first_error = error.first().unwrap();
        assert!(matches!(
            first_error,
            LinterError::DuplicateGitMirrors(_, _)
        ));
        write(lorry_path, TEST_LORRY_NO_REF_PATTERNS).unwrap();
        let error = linter.lint().err().unwrap();
        let first_error = error.first().unwrap();
        assert!(matches!(first_error, LinterError::RefPattern(_, _)));
    }

    #[test]
    fn test_linter_duplicate_raw_files() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let config_path = temp_dir.path().join(Path::new("lorry-controller.conf"));
        write(config_path, TEST_CONFIG_CONTENTS).unwrap();
        let lorry_path = temp_dir.path().join(Path::new("hello.lorry"));
        let lorry_path = lorry_path.as_path();
        write(lorry_path, TEST_LORRY_DUPLICATE_RAW_FILES).unwrap();
        let linter = Linter::new(temp_dir.path());
        let error = linter.lint().err().unwrap();
        let first_error = error.first().unwrap();
        assert!(matches!(first_error, LinterError::DuplicateRawFiles(_, _)));
        match first_error {
            LinterError::DuplicateRawFiles(url, _) => {
                assert!(url.as_str() == "https://example.org/hello-1.0.tar.xz")
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn test_linter_duplicate_git_mirrors() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let config_path = temp_dir.path().join(Path::new("lorry-controller.conf"));
        write(config_path, TEST_CONFIG_CONTENTS).unwrap();
        let lorry_path = temp_dir.path().join(Path::new("hello.lorry"));
        let lorry_path = lorry_path.as_path();
        write(lorry_path, TEST_LORRY_DUPLICATE_GIT_MIRRORS).unwrap();
        let linter = Linter::new(temp_dir.path());
        let error = linter.lint().err().unwrap();
        let first_error = error.first().unwrap();
        assert!(matches!(
            first_error,
            LinterError::DuplicateGitMirrors(_, _)
        ));
        match first_error {
            LinterError::DuplicateGitMirrors(url, _) => {
                assert_eq!(url.as_str(), "https://some.url/")
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn test_linter_no_ref_patterns() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let config_path = temp_dir.path().join(Path::new("lorry-controller.conf"));
        write(config_path, TEST_CONFIG_CONTENTS).unwrap();
        let lorry_path = temp_dir.path().join(Path::new("hello.lorry"));
        let lorry_path = lorry_path.as_path();
        write(lorry_path, TEST_LORRY_NO_REF_PATTERNS).unwrap();
        let linter = Linter::new(temp_dir.path());
        let error = linter.lint().err().unwrap();
        let first_error = error.first().unwrap();
        assert!(matches!(first_error, LinterError::RefPattern(_, _)));
        match first_error {
            LinterError::RefPattern(url, _) => {
                assert_eq!(url.as_str(), "https://some.url/")
            }
            _ => unreachable!(),
        }
    }
}
