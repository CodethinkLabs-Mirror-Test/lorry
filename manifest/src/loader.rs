use std::collections::HashMap;

use crate::{namespace::Namespace, Manifest};

/// Merge all the manifests together into a unique vec
pub fn merge(manifests: &[Manifest], namespace: Option<&Namespace>) -> Vec<Manifest> {
    let merged = manifests.iter().fold(
        HashMap::<Namespace, Manifest>::new(),
        |mut accm, manifest| {
            let real_namespace = if let Some(parent) = namespace {
                parent.join(&manifest.namespace)
            } else {
                manifest.namespace.clone()
            };
            let mut manifest = manifest.clone();
            manifest.with_namespace(&real_namespace);
            if let Some(other) = accm.get_mut(&real_namespace) {
                other.merge(&manifest);
            } else {
                accm.insert(real_namespace.clone(), manifest);
            }
            accm
        },
    );
    let mut values: Vec<Manifest> = merged.into_values().collect();
    values.sort_by(|first, second| {
        let ns1 = first.namespace.to_string();
        let ns2 = second.namespace.to_string();
        ns1.cmp(&ns2)
    });
    values
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use url::Url;

    use crate::{Digest, Entity};

    use super::*;

    #[test]
    fn load_merge() {
        let merged = merge(
            &[
                Manifest {
                    namespace: Namespace::from_str("aaa").unwrap(),
                    entities: vec![Entity::RawFile {
                        destination: None,
                        url: Url::parse("http://example.org/fuu.tar.gz").unwrap(),
                        digest: Digest::Sha256Sum {
                            value: String::default(),
                        },
                    }],
                },
                Manifest {
                    namespace: Namespace::from_str("aaa").unwrap(),
                    entities: vec![Entity::RawFile {
                        destination: None,
                        url: Url::parse("http://example.org/bar.tar.gz").unwrap(),
                        digest: Digest::Sha256Sum {
                            value: String::default(),
                        },
                    }],
                },
                Manifest {
                    namespace: Namespace::from_str("bbb").unwrap(),
                    entities: vec![Entity::RawFile {
                        destination: None,
                        url: Url::parse("http://example.org/baz.tar.gz").unwrap(),
                        digest: Digest::Sha256Sum {
                            value: String::default(),
                        },
                    }],
                },
            ],
            Some(&Namespace::from_str("default").unwrap()),
        );
        assert!(merged.len() == 2);
        let first = merged.first().unwrap();
        println!("{:?} {:?}", first.namespace, first.entities);
        assert!(first.entities.len() == 2);
        assert!(merged.get(1).unwrap().entities.len() == 1);
    }
}
