pub mod namespace;

pub mod loader;

use std::{path::Path, time::Duration};

use relative_path::RelativePathBuf;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::namespace::Namespace;

/// Maximum time a download operation can take
#[derive(Serialize, Deserialize)]
pub struct Timeout(Duration);

/// Interval at which a resource should be refreshed (only applicable to
/// git mirrors). Value must be greater than 30m or it is a configuration
/// error. We do not spam upstreams.
#[derive(Serialize, Deserialize)]
pub struct Interval(Duration);

/// Digest to verify the integrity of a build asset.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(tag = "kind")]
pub enum Digest {
    /// Git specific SHA1
    GitSha1 {
        value: String,
    },
    Sha256Sum {
        value: String,
    },
    Sha512Sum {
        value: String,
    },
}

/// An entity represents some asset that is used during a build process.
#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
#[serde(tag = "kind")]
pub enum Entity {
    /// Represents a single commit within a repository, a compatible subset
    /// of a GitMirror. This is equivalent to defining a Git Mirror:
    /// GitMirror {
    ///   ...
    ///   ref_patterns: vec![
    ///     Digest::GitSha("c3cc278adf167dfafeb1e45deec0aad773e231c2").to_string()]
    ///  }
    ///
    GitCommit {
        /// Upstream forge URL
        url: url::Url,
        digest: Digest,
    },
    /// Represents an entire Git repository which will be periodically
    /// mirrored from it's upstream source.
    GitRepository {
        /// Unique name for the repository mirror
        name: String,
        /// Upstream forge URL
        url: url::Url,
        /// Only mirror these refs, see existing Lorry documentation.
        ref_patterns: Option<Vec<String>>,
        // ignore_patterns are only applied in the scope of a single
        // mirror rather than against all mirrors
        ignore_patterns: Option<Vec<String>>,
    },
    /// An arbitrary blob available for download over the internet. The use of
    /// namespaces in the main Lorry config and the manifest can be used to
    /// avoid conflicts. Identical files with the same digest are silently
    /// ignored. Conflicts which are not detected by the linter will result in
    /// a runtime warning and notification.
    RawFile {
        /// Relative key path for storing this file, if none is specified then
        /// the last component will be used e.g. http://example.org/fuu.tar.gz
        /// would be stored in ./fuu.tar.gz.
        destination: Option<RelativePathBuf>,
        /// HTTP address containing the asset.
        url: url::Url,
        /// Digest is a mandatory field used for integrity checking.
        digest: Digest,
    },
}

impl Entity {
    fn default_destination(url: &Url, destination: &Option<RelativePathBuf>) -> RelativePathBuf {
        if let Some(destination) = destination {
            destination.clone()
        } else {
            let default_name = url
                .path_segments()
                .map_or(String::default(), |mut segments| {
                    segments
                        .next_back()
                        .map(|segment| segment.to_string())
                        .unwrap_or_default()
                });
            RelativePathBuf::from_path(Path::new(&default_name)).unwrap()
        }
    }

    fn merge_string_vec(first: &mut Option<Vec<String>>, other: &Option<Vec<String>>) -> bool {
        if let Some(other) = other {
            if let Some(first) = first {
                let to_append: Vec<String> = other
                    .iter()
                    .filter_map(|other_pattern| {
                        if !first.contains(other_pattern) {
                            Some(other_pattern.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
                let merged = !to_append.is_empty();
                first.extend(to_append);
                merged
            } else {
                *first = Some(other.clone());
                true
            }
        } else {
            false
        }
    }

    pub fn merge(&mut self, other: &Entity) -> bool {
        if self == other {
            return false;
        }
        match other {
            Entity::GitCommit { url: _, digest: _ } => todo!(),
            Entity::GitRepository {
                name: other_name,
                url: other_url,
                ref_patterns: other_ref_patterns,
                ignore_patterns: other_ignore_patterns,
            } => match self {
                Entity::GitRepository {
                    name,
                    url,
                    ref_patterns,
                    ignore_patterns,
                } => {
                    if name == other_name && url == other_url {
                        let mut merges = 0;
                        if Entity::merge_string_vec(ref_patterns, other_ref_patterns) {
                            merges += 1;
                        }
                        if Entity::merge_string_vec(ignore_patterns, other_ignore_patterns) {
                            merges += 1;
                        }
                        return merges > 0;
                    };
                    false
                }
                _ => false,
            },
            Entity::RawFile {
                destination: other_destination,
                url: other_url,
                digest: other_digest,
            } => match self {
                Entity::RawFile {
                    destination,
                    url,
                    digest,
                } => {
                    if Entity::default_destination(url, destination)
                        == Entity::default_destination(other_url, other_destination)
                    {
                        *url = other_url.clone();
                        *digest = other_digest.clone();
                        return true;
                    };
                    false
                }
                _ => false,
            },
        }
    }
}

/// A manifest describing the resources needed to build a software project.
#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
pub struct Manifest {
    /// An optional prefix used in addition to the namespace defined in the
    /// Lorry configuration file.
    pub namespace: Namespace,
    /// All entities required to build the software project.
    pub entities: Vec<Entity>,
}

impl Manifest {
    /// Set the namespace of the manifest
    pub fn with_namespace(&mut self, namespace: &Namespace) -> &mut Self {
        self.namespace = namespace.clone();
        self
    }

    /// Merge the entity definitions of another manifest into this one.
    pub fn merge(&mut self, other: &Manifest) {
        if self.namespace != other.namespace {
            return;
        }

        let merged: Vec<usize> = other
            .entities
            .iter()
            .enumerate()
            .filter_map(|(idx, other_entity)| {
                let modified = self.entities.iter_mut().find_map(|entity| {
                    if entity.merge(other_entity) {
                        Some(idx)
                    } else {
                        None
                    }
                });
                modified
            })
            .collect();

        self.entities.extend(other.entities.iter().enumerate().fold(
            Vec::new(),
            |mut accm, (idx, entity)| {
                if merged.contains(&idx) {
                    return accm;
                };
                accm.push(entity.clone());
                accm
            },
        ));
    }
}

#[cfg(test)]
mod test {

    use std::str::FromStr;

    use super::*;

    #[test]
    fn manifest_merge_empty() {
        let mut m1 = Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: Vec::default(),
        };
        m1.merge(&Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: Vec::default(),
        });
        assert!(m1.entities.is_empty());
    }

    #[test]
    fn manifest_merge_different_ns() {
        let mut m1 = Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: Vec::default(),
        };
        m1.merge(&Manifest {
            namespace: Namespace::from_str("/hello/world/fuu").unwrap(),
            entities: vec![Entity::RawFile {
                url: url::Url::parse("http://example.org").unwrap(),
                digest: Digest::Sha256Sum {
                    value: String::default(),
                },
                destination: None,
            }],
        });
        assert!(m1.entities.is_empty());
    }

    #[test]
    fn manifest_merge_partial_eq_repository() {
        let mut m1 = Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: Vec::default(),
        };
        m1.merge(&Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: vec![Entity::GitRepository {
                url: url::Url::parse("http://example.org").unwrap(),
                name: String::from("hello-repository"),
                ref_patterns: Some(vec![String::from("ma*")]),
                ignore_patterns: Some(vec![String::from("dev-*")]),
            }],
        });
        m1.merge(&Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: vec![
                Entity::GitRepository {
                    url: url::Url::parse("http://example.org").unwrap(),
                    name: String::from("hello-repository"),
                    ref_patterns: Some(vec![String::from("main"), String::from("master")]),
                    ignore_patterns: Some(vec![String::from("fuu-*")]),
                },
                Entity::RawFile {
                    destination: None,
                    url: url::Url::parse("http://example.org/some-file.txt").unwrap(),
                    digest: Digest::Sha256Sum {
                        value: String::from("AAAAA"),
                    },
                },
            ],
        });
        assert!(m1.entities.len() == 2);
        let first_entity = m1.entities.first().unwrap();
        match first_entity {
            Entity::GitRepository {
                name,
                url,
                ref_patterns,
                ignore_patterns,
            } => {
                assert!(name == "hello-repository");
                assert!(url.host_str().unwrap() == "example.org");
                assert!(ref_patterns.as_ref().is_some_and(|patterns| {
                    patterns.len() == 3
                        && patterns.first().unwrap() == "ma*"
                        && patterns.get(1).unwrap() == "main"
                        && patterns.get(2).unwrap() == "master"
                }));
                assert!(ignore_patterns
                    .as_ref()
                    .is_some_and(|patterns| patterns.last().unwrap() == "fuu-*"))
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn manifest_merge_duplicate_raw_file() {
        let mut m1 = Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: vec![Entity::RawFile {
                destination: None,
                url: Url::parse("http://example.org/fuu.tar.gz").unwrap(),
                digest: Digest::Sha256Sum {
                    value: String::from("AAAA"),
                },
            }],
        };

        m1.merge(&Manifest {
            namespace: Namespace::from_str("/hello/world").unwrap(),
            entities: vec![Entity::RawFile {
                destination: Some(RelativePathBuf::from_path(Path::new("./fuu.tar.gz")).unwrap()),
                url: Url::parse("http://example.com/bar.tar.gz").unwrap(),
                digest: Digest::Sha256Sum {
                    value: String::from("AAAA"),
                },
            }],
        });

        assert!(matches!(
            m1.entities.first().unwrap(),
            Entity::RawFile {
                destination: _,
                url: _,
                digest: _
            }
        ));
    }
}
