use std::path::Path;

use manifest::{namespace::Namespace, Manifest};
use workerlib::{execute::GitOperation, fetch::FetchOperation, workspace::Workspace};

use crate::{config::ManifestSource, read_config::CONFGIT_DIR_NAME};

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Failed to load manifest from {path}: {error}")]
    IO { path: String, error: std::io::Error },
    #[error("Toml Deserialization: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("Cannot initialize workspace: {0}")]
    Workspace(#[from] workerlib::workspace::Error),
    #[error("Git execution error: {0}")]
    Fetch(#[from] workerlib::execute::Error),
    /// The repository must have a file within called manifest.toml.
    /// TODO: make configurable
    /// TODO: allow trying multiple names
    #[error("Remote source {namespace} does not contain a manifest")]
    ManifestNotFound { namespace: Namespace },
    #[error("Manifest cannot be loaded: {message}")]
    ManifestCannotBeLoaded { message: String },
}

/// Wrap around the entity configuration and load disperate remote sources
/// into one complete manifest. This should eventually replace most of the
/// code in read_config.rs. WIP
pub struct Wrapper<'a> {
    pub sources: &'a [ManifestSource],
    pub working_dir: &'a Path,
}

impl Wrapper<'_> {
    async fn load(&self) -> Result<Vec<Manifest>, Error> {
        let mut manifests: Vec<Manifest> = Vec::new();
        for source in self.sources.iter() {
            match source {
                ManifestSource::Local { namespace, path } => {
                    let manifest_str =
                        std::fs::read_to_string(path.as_path()).map_err(|e| Error::IO {
                            path: path.to_string_lossy().to_string(),
                            error: e,
                        })?;
                    let mut manifest: Manifest = toml::from_str(&manifest_str)?;
                    manifest.with_namespace(&namespace.join(&manifest.namespace));
                    manifests.push(manifest);
                }
                ManifestSource::Repository {
                    namespace,
                    url,
                    file_path,
                    branch,
                    update_period: _,
                    connection_timeout: _,
                } => {
                    // FIXME need some validation here
                    let confgit_space = format!("{}_{}", CONFGIT_DIR_NAME, namespace);
                    let workspace = &Workspace::new(self.working_dir, &confgit_space);
                    workspace.init_if_missing(false, true)?;
                    tracing::info!(
                        "Manifest workspace initialized @ {:?}",
                        workspace.repository_path()
                    );
                    let target_url = &url.authenticated();
                    // FIXME
                    let refs = &[workerlib::remote::Ref::from(branch.as_str())];
                    let fetch_op = &FetchOperation {
                        workspace,
                        target_url,
                        ref_names: Some(refs),
                    };
                    fetch_op.execute().await?;
                    tracing::info!("Manifest content refreshed successfully");
                    let manifest_str =
                        workerlib::read_file::read_file(workspace, Path::new(file_path)).map_err(
                            |e| Error::ManifestCannotBeLoaded {
                                message: e.to_string(),
                            },
                        )?;
                    if let Some(manifest_str) = manifest_str {
                        let mut manifest: Manifest = toml::from_str(&manifest_str)?;
                        manifest.with_namespace(&namespace.join(&manifest.namespace));
                        manifests.push(manifest);
                    } else {
                        return Err(Error::ManifestNotFound {
                            namespace: namespace.clone(),
                        });
                    }
                }
                ManifestSource::Static {
                    namespace,
                    manifest,
                } => {
                    let mut manifest = manifest.clone();
                    manifest.with_namespace(&namespace.join(&manifest.namespace));
                    manifests.push(manifest);
                }
            }
        }
        Ok(manifests)
    }

    pub async fn dump(&self) -> Result<(), Error> {
        let merged = manifest::loader::merge(self.load().await?.as_slice(), None);
        let as_str = serde_json::to_string_pretty(&merged).unwrap();
        println!("{}", as_str);
        Ok(())
    }
}

#[cfg(test)]
mod tests {}
