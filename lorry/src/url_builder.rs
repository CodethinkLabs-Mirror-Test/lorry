//!
//! Build URLs of targets
//!

use std::path::PathBuf;

use url::Url;
use workerlib::redact;

#[cfg(feature = "github")]
use crate::config::GitHubAppAuth;
use crate::{comms::LorryPath, config::TokenSource};

/// URLBuilder Errors
#[derive(thiserror::Error, Debug)]
pub enum UrlBuilderError {
    #[error("Could not read token file: {0}")]
    CannotReadToken(#[from] std::io::Error),
    #[error("Url cannot be constructed for some reason: {0}")]
    CannotConstructUrl(String),
    #[error("Could not generate ephermal token: {0}")]
    NoEphermalToken(Box<dyn std::error::Error>),
}

/// Resolve a private token/token file
///
/// Prioritises private token over token file.
#[derive(Clone, Debug, Default)]
pub struct TokenBuilder {
    private_token: Option<TokenSource>,
    #[cfg(feature = "github")]
    github_app: Option<GitHubAppAuth>,
}

impl TokenBuilder {
    fn build(&self, target_path: &LorryPath) -> Result<Option<String>, UrlBuilderError> {
        match &self.private_token {
            Some(TokenSource::Token(t)) => return Ok(Some(t.to_string())),
            Some(TokenSource::File(f)) => {
                let contents = std::fs::read_to_string(std::path::absolute(f)?.canonicalize()?)?;
                return Ok(Some(contents.trim().to_string()));
            }
            None => {}
        }
        #[cfg(feature = "github")]
        if let Some(app_creds) = &self.github_app {
            tracing::debug!("Going to auth as an app for {}", target_path);
            let key = jsonwebtoken::EncodingKey::from_rsa_pem(
                &std::path::absolute(&app_creds.private_key_file)
                    .and_then(|x| x.canonicalize())
                    .and_then(std::fs::read)
                    .map_err(UrlBuilderError::CannotReadToken)?,
            )
            .map_err(|e| UrlBuilderError::NoEphermalToken(e.into()))?;

            tracing::debug!("Driving {}", target_path);
            // just drive the asyncronous network request forwards to
            // completion. Don't care that this blocks, I'm much more
            // concerned about keeping this boundary sync.
            let tok = futures::executor::block_on(crate::downstream::github::get_token(
                &crate::downstream::github::GitHubAuthSource::App {
                    app_id: app_creds.app_id,
                    private_key: key,
                },
                target_path,
                None,
            ))
            .map_err(|e| UrlBuilderError::NoEphermalToken(e.into()))?;
            // Hmm this only works once. Maybe the fact that configt is authing while the pull/push is also authing breaks it?
            tracing::debug!("Drove {}", target_path);
            return Ok(Some(tok));
        }

        Ok(None)
    }
}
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
#[derive(Clone, Debug, Default)]
pub struct UrlBuilder {
    pub hostname: Option<String>,
    pub base_dir: Option<String>,
    pub username: Option<String>,
    pub token_builder: TokenBuilder,
    pub port: Option<u16>,
    pub insecure: Option<bool>,
}

impl UrlBuilder {
    /// Hostname implies HTTP/SSH
    pub fn hostname(mut self, hostname: &str) -> Self {
        self.hostname = Some(hostname.to_string());
        self
    }

    /// File url root directory
    pub fn base_dir(mut self, base_dir: &str) -> Self {
        self.base_dir = Some(base_dir.to_string());
        self
    }

    /// Username for basic authentication
    pub fn username(mut self, username: Option<String>) -> Self {
        self.username = username;
        self
    }

    /// Gitlab private token, whether from file or a literal
    pub fn private_token(mut self, private_token: Option<TokenSource>) -> Self {
        self.token_builder.private_token = private_token;
        #[cfg(feature = "github")]
        {
            self.token_builder.github_app = None;
        }
        self
    }

    #[cfg(feature = "github")]
    pub fn github_app_token(mut self, app_auth: GitHubAppAuth) -> Self {
        self.token_builder.private_token = None;
        self.token_builder.github_app = Some(app_auth);
        self
    }

    /// Set the url port
    pub fn port(mut self, port: Option<u16>) -> Self {
        self.port = port;
        self
    }

    /// HTTP/HTTPS
    pub fn insecure(mut self, insecure: bool) -> Self {
        self.insecure = if insecure { Some(true) } else { None };
        self
    }

    /// Build an HTTP Url
    fn build_http(&self, token: &str, hostname: &str) -> Result<Url, UrlBuilderError> {
        let mut url = Url::parse(&format!(
            "{}://{}",
            if self.insecure.is_some_and(|enabled| enabled) {
                tracing::debug!("UrlBuilder is using HTTP");
                "http"
            } else {
                "https"
            },
            hostname
        ))
        .map_err(|e| UrlBuilderError::CannotConstructUrl(redact::redact(&e.to_string())))?;
        let username = self.username.clone().unwrap_or(String::from("oauth2"));
        url.set_username(&username)
            .map_err(|_| UrlBuilderError::CannotConstructUrl(redact::redact(&url)))?;
        url.set_password(Some(token))
            .map_err(|_| UrlBuilderError::CannotConstructUrl(redact::redact(&url)))?;
        if let Some(port) = self.port {
            url.set_port(Some(port))
                .map_err(|_| UrlBuilderError::CannotConstructUrl(redact::redact(&url)))?;
        };
        Ok(url)
    }

    /// Build an SSH Url
    fn build_ssh(&self, hostname: &str) -> Result<Url, UrlBuilderError> {
        tracing::debug!("UrlBuilder is using SSH");
        let mut url = Url::parse(&format!("ssh://git@{hostname}"))
            .map_err(|e| UrlBuilderError::CannotConstructUrl(redact::redact(&e)))?;
        if let Some(ref username) = self.username {
            url.set_username(username)
                .map_err(|_| UrlBuilderError::CannotConstructUrl(redact::redact(&url)))?;
        }
        if let Some(port) = self.port {
            url.set_port(Some(port))
                .map_err(|_| UrlBuilderError::CannotConstructUrl(redact::redact(&url)))?;
        };
        Ok(url)
    }

    /// Build a file Url for local downstream
    fn build_file(&self, base_dir: &str, repository: &str) -> Result<Url, UrlBuilderError> {
        tracing::debug!("UrlBuilder is using FILE");
        let path = PathBuf::from(format!("{base_dir}/{repository}/git-repository"));
        let file_url = Url::from_file_path(&path)
            .map_err(|_| UrlBuilderError::CannotConstructUrl(path.display().to_string()))?;
        Ok(file_url)
    }

    /// Build a URL with needed authentication
    #[tracing::instrument(name = "url", skip_all, fields(lorry = repository))]
    pub fn build(&self, repository: &str) -> Result<Url, UrlBuilderError> {
        tracing::info!("Building url for: {:?}", repository);
        // if hostname is specified, build a url for a gitlab downstream
        if let Some(hostname) = &self.hostname {
            let suffixed_repository = if repository.ends_with(".git") {
                repository.to_string()
            } else {
                let mut repository = repository.to_string();
                repository.push_str(".git");
                repository
            };

            tracing::debug!("Getting token for: {:?}", repository);
            let token = self.token_builder.build(&LorryPath::new(
                suffixed_repository
                    .strip_prefix("/")
                    .unwrap_or(&suffixed_repository)
                    .to_owned(),
            ))?;
            tracing::debug!("Got token for: {:?}", repository);

            // having a token specified implies HTTP/HTTPS authentication // TODO FUCK OFF NO IT DOESN'T
            let url = if let Some(ref token) = token {
                self.build_http(token, hostname)?
            } else {
                self.build_ssh(hostname)?
            };

            let url = url
                .join(&suffixed_repository)
                .map_err(|_| UrlBuilderError::CannotConstructUrl(redact::redact(&url)))?;
            tracing::debug!(url = redact::redact(&url));
            Ok(url)

        // If base_dir is specified, build a url for a local downstream
        } else if let Some(base_dir) = &self.base_dir {
            let file = self.build_file(base_dir, repository)?;
            tracing::debug!(file = file.to_string());
            Ok(file)
        } else {
            Err(UrlBuilderError::CannotConstructUrl(String::from(
                "Hostname or base_dir not specified",
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, io::Write};
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn url_builder_token() {
        let mut builder = UrlBuilder::default()
            .hostname("localhost")
            .private_token(Some(TokenSource::Token("super-secret-token".to_string())))
            .port(Some(8080));
        let target = builder.build("rsc/hello").unwrap();
        assert!(
            target.to_string() == "https://oauth2:super-secret-token@localhost:8080/rsc/hello.git"
        );
        // disable https
        builder.insecure = Some(true);
        let target = builder.build("rsc/hello").unwrap();
        assert!(
            target.to_string() == "http://oauth2:super-secret-token@localhost:8080/rsc/hello.git"
        );
    }

    #[test]
    fn url_builder_ssh() {
        let builder = UrlBuilder::default().hostname("localhost").port(Some(2222));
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

        let builder = UrlBuilder::default()
            .hostname("localhost")
            .insecure(true)
            .private_token(Some(TokenSource::File(tempfile_path)))
            .port(Some(8080));
        let target = builder.build("rsc/hello").unwrap();
        assert!(target.to_string() == "http://oauth2:token@localhost:8080/rsc/hello.git");
    }

    #[test]
    fn url_builder_file() {
        let base_dir = "/foo/bar";
        let repo = "lorry/lorry";

        let target = UrlBuilder::default()
            .base_dir(base_dir)
            .build(repo)
            .unwrap();

        assert!(target.to_string() == "file:///foo/bar/lorry/lorry/git-repository");
    }
}
