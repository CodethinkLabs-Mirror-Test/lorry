use std::iter::Iterator;
use std::{fmt::Display, str::FromStr};

use regex::Regex;
use relative_path::{RelativePath, RelativePathBuf};
use serde::{Deserialize, Serialize};

const SEPARATOR: &str = "/";

const NAME_REGEXP_MATCH: &str = r"^[a-z0-9]+(?:[._-][a-z0-9]+)*";

#[derive(Debug)]
pub enum NamespaceError {
    InvalidInput { input: String },
    Empty,
}

impl std::error::Error for NamespaceError {}

impl std::fmt::Display for NamespaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NamespaceError::InvalidInput { input } => {
                write!(
                    f,
                    "Namespace should match regexp: {}, got: {}",
                    NAME_REGEXP_MATCH, input
                )
            }
            NamespaceError::Empty => write!(f, "Namespace cannot be an empty string"),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Namespace(Vec<String>);

impl Default for Namespace {
    fn default() -> Self {
        Namespace(vec![String::from("default")])
    }
}

impl Serialize for Namespace {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_string().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Namespace {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let namespace_str = String::deserialize(deserializer)?;
        let namespace = Namespace::from_str(&namespace_str).map_err(serde::de::Error::custom)?;
        Ok(namespace)
    }
}

impl Namespace {
    pub fn join(&self, other: &Namespace) -> Self {
        let mut parts: Vec<String> = self.parts().to_vec();
        parts.extend(other.parts().to_vec());
        Namespace(parts)
    }

    pub fn path(&self) -> RelativePathBuf {
        RelativePath::new(&self.0.join(SEPARATOR)).to_relative_path_buf()
    }

    pub fn name(&self) -> String {
        self.0.last().cloned().unwrap()
    }

    pub fn parts(&self) -> &[String] {
        self.0.as_slice()
    }

    fn to_parts<'a>(
        path: &str,
        parts: &mut impl Iterator<Item = &'a str>,
    ) -> Result<Vec<String>, NamespaceError> {
        let regexp = Regex::new(NAME_REGEXP_MATCH).unwrap();
        parts.try_fold(Vec::new(), |mut accm, part| {
            if part.is_empty() {
                return Ok(accm);
            }
            if !regexp.is_match(part) {
                return Err(NamespaceError::InvalidInput {
                    input: path.to_string(),
                });
            };
            accm.push(part.to_string());
            Ok(accm)
        })
    }
}

impl TryFrom<&[&str]> for Namespace {
    type Error = NamespaceError;

    fn try_from(value: &[&str]) -> Result<Self, Self::Error> {
        Namespace::from_str(value.join(SEPARATOR).as_str())
    }
}

impl TryFrom<&[String]> for Namespace {
    type Error = NamespaceError;

    fn try_from(value: &[String]) -> Result<Self, Self::Error> {
        Namespace::from_str(value.join(SEPARATOR).as_str())
    }
}

impl FromStr for Namespace {
    type Err = NamespaceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts = Namespace::to_parts(s, &mut s.split(SEPARATOR))?;
        if parts.is_empty() {
            return Err(NamespaceError::Empty);
        }
        Ok(Namespace(parts))
    }
}

impl IntoIterator for Namespace {
    type Item = String;
    type IntoIter = std::vec::IntoIter<String>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl Display for Namespace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.join(SEPARATOR))
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn namespace() {
        Namespace::from_str("fuu").unwrap();
        Namespace::from_str("fuu/bar").unwrap();
        Namespace::from_str("fuu/bar/baz/").unwrap();
        Namespace::from_str("fuu/bar/baz/qux").unwrap();
        Namespace::from_str("fuu/b_ar/baz/qux").unwrap();
        Namespace::try_from(vec!["fuu", "bar"].as_slice()).unwrap();
        assert!(Namespace::from_str("").is_err());
        assert!(Namespace::try_from(Vec::<String>::new().as_slice()).is_err());
    }
}
