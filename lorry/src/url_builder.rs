//!
//! Build URLs of targets
//!
use std::path::{Path, PathBuf};

use url::Url;
use workerlib::redact;

/// URLBuilder Errors
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Could not read token file: {0}")]
    CannotReadToken(#[from] std::io::Error),
    #[error("Url cannot be constructed for some reason: {0}")]
    CannotConstructUrl(String),
}
/// Resolve a private token/token file
///
/// Prioritises private token over token file.
#[derive(Clone, Debug, Default)]
pub struct TokenBuilder {
    private_token: Option<String>,
    token_file: Option<PathBuf>,
}

impl TokenBuilder {
    fn build(&self) -> Result<Option<String>, Error> {
        if let Some(private_token) = &self.private_token {
            Ok(Some(private_token.clone()))
        } else if let Some(private_token_path) = &self.token_file {
            let contents = std::fs::read_to_string(private_token_path)?;
            Ok(Some(contents.trim().to_string()))
        } else {
            Ok(None)
        }
    }
}
/// Url is ready to be built
///
/// Trait that provides a function to build the desired Url. Implemented for
/// ConstructUrl so that it can be used dynamically in the Scheduler
pub trait BuildUrl: Send + Sync + 'static {
    fn build(&self, repository: &str) -> Result<Url, Error>;
}

/// Construct a Url for your chosen downstream
///
/// State can be one of Hostname and BaseDir depending on your desired Url
/// scheme:
/// - Hostname: HTTP/SSH
/// - BaseDir: File
///
/// A build function is provided to consume configuration and construct
/// a [`Url`].
#[derive(Clone, Debug)]
pub struct ConstructUrl<S> {
    pub _inner: UrlInner,
    pub state: S,
}

/// Configure [`ConstructUrl`] to build a Url using the HTTP/SSH scheme
///
/// Field takes a hostname.
#[derive(Clone, Debug)]
pub struct Hostname(pub String);

/// Configure [`ConstructUrl`] to build a Url using the file scheme.
///
/// Field takes a base directory.
#[derive(Clone, Debug)]
pub struct BaseDir(PathBuf);

/// Additional fields to configure the desired Url
///
/// The setters for this struct become available once ConstructUrl is
/// configured for HTTP/SSH.
#[derive(Default, Debug, Clone)]
pub struct UrlInner {
    pub username: Option<String>,
    pub token_builder: TokenBuilder,
    pub port: Option<u16>,
    pub insecure: Option<bool>,
}
/// Entry point for constructing a [`ConstructUrl`]
///
/// URLBuilder constructs URLs for downstreams and remote lorry configurations
/// with authentication data
///
/// * If a hostname is supplied, HTTP/HTTPS is selected over File.
/// * If a private token is supplied, HTTP/HTTPS is selected over SSH.
///
/// # Example
///
/// ```yaml
/// [downstream]
/// kind = "gitlab"
/// username = "oauth2"
/// hostname = "127.0.0.1:9999"
/// insecure-http = true
/// private-token = "GPLAT..."
/// ```
///
/// -> `http://127.0.0.1:9999/oauth2:GPLAT.../`
/// Consumed to construct a [`ConstructUrl`]
#[derive(Default, Debug, Clone)]
pub struct UrlBuilder {
    hostname: Option<String>,
    base_dir: Option<PathBuf>,
}

impl UrlBuilder {
    /// Create a new UrlBuilder
    pub fn new() -> Self {
        UrlBuilder::default()
    }
    /// Provide a hostname and configure [`ConstructUrl`] for HTTP/SSH
    pub fn hostname(self, hostname: &str) -> ConstructUrl<Hostname> {
        ConstructUrl {
            _inner: UrlInner::default(),
            state: Hostname(self.hostname.unwrap_or(hostname.to_string())),
        }
    }

    /// Provide a base directory and configure [`ConstructUrl`] for File
    pub fn base_dir(self, base_dir: &Path) -> ConstructUrl<BaseDir> {
        ConstructUrl {
            _inner: UrlInner::default(),
            state: BaseDir(self.base_dir.unwrap_or(base_dir.to_path_buf())),
        }
    }
}

/// ConstructUrl has been configured for HTTP/SSH
///
/// [`UrlInner`] is configurable from functions in this impl.
/// ConstructUrl<Hostname> infers `HTTP/SSH` from the specification of a token:
/// - Token provided: HTTP
/// - No token: SSH
///
/// This is to handle our use case in [`crate::load_confgit_source`] where a
/// UrlBuilder is created from parsing a confgit.
impl ConstructUrl<Hostname> {
    /// Build an HTTP Url
    fn build_http(&self, token: &str) -> Result<Url, Error> {
        let mut url = Url::parse(&format!(
            "{}://{}",
            if self._inner.insecure.is_some_and(|enabled| enabled) {
                "http"
            } else {
                "https"
            },
            self.state.0
        ))
        .map_err(|e| Error::CannotConstructUrl(redact::redact(&e.to_string())))?;
        let username = self
            ._inner
            .username
            .clone()
            .unwrap_or(String::from("oauth2"));
        url.set_username(&username)
            .map_err(|_| Error::CannotConstructUrl(redact::redact(&url)))?;
        url.set_password(Some(token))
            .map_err(|_| Error::CannotConstructUrl(redact::redact(&url)))?;
        if let Some(port) = self._inner.port {
            url.set_port(Some(port))
                .map_err(|_| Error::CannotConstructUrl(redact::redact(&url)))?;
        };
        Ok(url)
    }

    /// Build an SSH Url
    fn build_ssh(&self) -> Result<Url, Error> {
        let mut url = Url::parse(&format!("ssh://git@{}", self.state.0))
            .map_err(|e| Error::CannotConstructUrl(redact::redact(&e.to_string())))?;
        if let Some(ref username) = self._inner.username {
            url.set_username(username)
                .map_err(|_| Error::CannotConstructUrl(redact::redact(&url)))?;
        }
        if let Some(port) = self._inner.port {
            url.set_port(Some(port))
                .map_err(|_| Error::CannotConstructUrl(redact::redact(&url)))?;
        };
        Ok(url)
    }

    /// Set authority username
    pub fn username(mut self, username: Option<String>) -> Self {
        self._inner.username = username;
        self
    }

    /// Set authority private token and set scheme to HTTP
    pub fn private_token(mut self, private_token: Option<String>) -> Self {
        self._inner.token_builder.private_token = private_token;
        self
    }

    /// Read a file to obtain private token for authority and set scheme to HTTP
    pub fn token_file(mut self, token_file: Option<PathBuf>) -> Self {
        self._inner.token_builder.token_file = token_file;
        self
    }

    /// Optional port
    pub fn port(mut self, port: Option<u16>) -> Self {
        self._inner.port = port;
        self
    }

    /// Configure HTTP/HTTPS
    pub fn insecure(mut self, insecure: bool) -> Self {
        self._inner.insecure = if insecure { Some(true) } else { None };
        self
    }
}

/// Implement BuildUrl for both ConstructUrl configurations so that they can be
/// dynamically used in the Scheduler.
///
/// HTTP/SSH
impl BuildUrl for ConstructUrl<Hostname> {
    fn build(&self, repository: &str) -> Result<Url, Error> {
        tracing::info!("Building URL for {:?}", repository);
        let token = self._inner.token_builder.build()?;
        // if hostname is specified, build a url for a gitlab downstream
        // having a token specified implies HTTP/HTTPS authentication
        let url = if let Some(ref token) = token {
            self.build_http(token)?
        } else {
            self.build_ssh()?
        };
        let repository = if repository.ends_with(".git") {
            repository.to_string()
        } else {
            let mut repository = repository.to_string();
            repository.push_str(".git");
            repository
        };
        let url = url
            .join(&repository)
            .map_err(|_| Error::CannotConstructUrl(redact::redact(&url)))?;
        Ok(url)
    }
}

/// Build a url for a target file
impl BuildUrl for ConstructUrl<BaseDir> {
    fn build(&self, repository: &str) -> Result<Url, Error> {
        tracing::info!("Building URL for {:?}", repository);
        let path = PathBuf::from(format!(
            "{}/{}/git-repository",
            self.state.0.display(),
            repository
        ));
        let file_url = Url::from_file_path(&path)
            .map_err(|_| Error::CannotConstructUrl(path.display().to_string()))?;
        Ok(file_url)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, io::Write};
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn url_builder_token() {
        let builder = UrlBuilder::new()
            .hostname("localhost")
            .private_token(Some("super-secret-token".to_string()))
            .port(Some(8080));
        let target = builder.build("rsc/hello").unwrap();
        assert!(
            target.to_string() == "https://oauth2:super-secret-token@localhost:8080/rsc/hello.git"
        );
        let builder = UrlBuilder::new()
            .hostname("localhost")
            .private_token(Some("super-secret-token".to_string()))
            .port(Some(8080))
            .insecure(true);
        // disable https
        let target = builder.build("rsc/hello").unwrap();
        assert!(
            target.to_string() == "http://oauth2:super-secret-token@localhost:8080/rsc/hello.git"
        );
    }

    #[test]
    fn url_builder_ssh() {
        let builder = UrlBuilder::new().hostname("localhost").port(Some(2222));
        let target = builder.build("rsc/hello").unwrap();
        assert!(target.to_string() == "ssh://git@localhost:2222/rsc/hello.git");
    }

    #[test]
    fn url_builder_token_file() {
        let tempdir = tempdir().expect("Could not get temporary directory");
        let tempfile_path = tempdir.path().join(".token");
        fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .create_new(true)
            .open(&tempfile_path)
            .unwrap();

        let mut tempfile_writer =
            fs::File::create(tempfile_path.clone()).expect("Could not create file");
        tempfile_writer
            .write_all(b"token")
            .expect("Could not write to tempfile");

        let builder = UrlBuilder::new()
            .hostname("localhost")
            .insecure(true)
            .token_file(Some(tempfile_path))
            .port(Some(8080));
        let target = builder.build("rsc/hello").unwrap();
        assert!(target.to_string() == "http://oauth2:token@localhost:8080/rsc/hello.git");
    }

    #[test]
    fn url_builder_file() {
        let base_dir = Path::new("/foo/bar");
        let repo = "lorry/lorry";

        let target = UrlBuilder::new().base_dir(base_dir).build(repo).unwrap();

        assert!(target.to_string() == "file:///foo/bar/lorry/lorry/git-repository");
    }
}
