use std::collections::BTreeMap;
use std::io::Error as IoError;
use std::path::Path;

use crate::download::FileDownloadError;
use crate::Arguments;
use crate::{
    download::download_file,
    lorry_specs::{MultipleRawFiles, RawFileURLMapping},
};

use relative_path::RelativePathBuf;
use walkdir::{Error as WalkDirError, WalkDir};

/// List of files to ignore when deleting data from the working directory
const IGNORE_FILES: &'static [&'static str] = &[".gitattributes"];

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Download error: {0}")]
    Download(#[from] FileDownloadError),
    #[error("FS error: {0}")]
    FS(#[from] WalkDirError),
    #[error("IO Error: {0}")]
    Io(#[from] IoError),
}
/// Either a remote URL or a local file
enum FileEntry {
    Metadata(std::fs::Metadata),
    Remote(url::Url),
}

/// Not actually a tree but a map of file system entries
struct FileTree(BTreeMap<RelativePathBuf, FileEntry>);

impl PartialEq for FileTree {
    fn eq(&self, other: &Self) -> bool {
        self.0.keys().cmp(other.0.keys()).is_eq()
    }
}

impl FileTree {
    /// Create a FileTree from the local file system
    pub fn from_path(path: &Path) -> Result<FileTree, walkdir::Error> {
        let mut tree: BTreeMap<RelativePathBuf, FileEntry> = BTreeMap::new();
        for entry in WalkDir::new(path) {
            let entry = entry?;
            if path == entry.path() {
                // skip root path
                continue;
            }
            let metadata = entry.metadata()?;
            if metadata.is_symlink() {
                // symlinks are ignored
                continue;
            }
            let entry_path = entry.into_path();
            let stripped =
                RelativePathBuf::from_path(entry_path.strip_prefix(path).unwrap()).unwrap();
            tree.insert(stripped, FileEntry::Metadata(metadata.clone()));
        }
        Ok(FileTree(tree))
    }

    /// Create a FileTree from an array of URL mappings
    pub fn from_urls(files: &[RawFileURLMapping]) -> FileTree {
        let mut tree: BTreeMap<RelativePathBuf, FileEntry> = BTreeMap::new();
        for file_entry in files {
            tree.insert(
                file_entry.destination.clone(),
                FileEntry::Remote(file_entry.url.clone()),
            );
        }
        FileTree(tree)
    }
}

/// Importer is used to download raw files from various places on the
/// internet and import them into a directory which is tracked with Git LFS.
pub struct Importer(pub MultipleRawFiles);

impl Importer {
    /// Ensure that the file system matches what is desired in the
    /// configuraiton. Files and directories on the filesystem which are not
    /// described in the configuration are removed. New files which are present
    /// in the configuration but not on the file system are downloaded. Files
    /// which are present in both the configuration and file system are assumed
    /// to be up to date.
    /// FIXME: See the last sentence above.
    /// FIXME: No file verification via hashing is currently performed.
    /// FIXME: This operation is single threaded and one slow host will cause
    /// the entire operation to hang.
    /// NOTE: Empty directories are ignored since they're ignored in Git.
    pub async fn ensure(self, work_dir: &Path, args: &Arguments) -> Result<bool, Error> {
        let current_tree = FileTree::from_path(work_dir)?;
        let desired_tree = FileTree::from_urls(self.0.urls.as_slice());
        if current_tree.eq(&desired_tree) {
            return Ok(false);
        }
        let mut modified = false;
        for (relative_path, entry) in current_tree.0 {
            if IGNORE_FILES.contains(&relative_path.to_string().as_str()) {
                tracing::debug!("ignoring file: {:?}", relative_path);
                continue;
            };
            if !desired_tree.0.contains_key(&relative_path) {
                let absolute_path = relative_path.to_path(work_dir);
                match entry {
                    FileEntry::Metadata(metadata) => {
                        tracing::debug!("removing file: {:?}", absolute_path);
                        if metadata.is_file() || metadata.is_symlink() {
                            std::fs::remove_file(absolute_path)?;
                            modified = true;
                        } else if metadata.is_dir() {
                            // directories not considered
                        }
                    }
                    FileEntry::Remote(_) => unreachable!(),
                }
            }
        }

        // ensure parent directories exist
        for (relative_path, entry) in &desired_tree.0 {
            match entry {
                FileEntry::Metadata(_) => unreachable!(),
                FileEntry::Remote(_) => {
                    if let Some(parent) = relative_path.parent() {
                        let parent_dir = parent.to_path(work_dir);
                        if std::fs::metadata(&parent_dir).is_err() {
                            tracing::debug!(
                                "creating parent directory: {}",
                                parent_dir.to_string_lossy()
                            );
                            std::fs::create_dir_all(&parent_dir)?;
                            modified = true;
                        }
                    }
                }
            }
        }

        for (relative_path, entry) in &desired_tree.0 {
            let target_path = relative_path.to_path(work_dir);
            match entry {
                FileEntry::Metadata(_) => unreachable!(),
                FileEntry::Remote(url) => {
                    if std::fs::metadata(&target_path).is_ok_and(|metadata| metadata.is_file()) {
                        tracing::debug!("file {:?} already exists", target_path);
                        continue;
                    }
                    download_file(&target_path, url, false, args).await?;
                    modified = true
                }
            }
        }

        Ok(modified)
    }
}

#[cfg(test)]
mod tests {

    use std::path::Path;

    use super::*;

    use crate::lorry_specs::RawFileURLMapping;

    use mockito::Server;
    use relative_path::RelativePathBuf;
    use tempfile::tempdir;
    use url::Url;

    #[tokio::test]
    pub async fn test_importer_empty_dir() {
        let mut server = Server::new_async().await;
        let content_url_1 = server
            .mock("GET", "/content-1.txt")
            .with_body("content-1")
            .with_status(200)
            .create_async()
            .await;

        let content_url_2 = server
            .mock("GET", "/content-2.txt")
            .with_body("content-2")
            .with_status(200)
            .create_async()
            .await;

        let importer = Importer(MultipleRawFiles {
            urls: vec![
                RawFileURLMapping {
                    destination: RelativePathBuf::from_path(Path::new("content-1.txt")).unwrap(),
                    url: Url::parse(&(server.url() + "/content-1.txt")).unwrap(),
                },
                RawFileURLMapping {
                    destination: RelativePathBuf::from_path(Path::new("a/b/content-2.txt"))
                        .unwrap(),
                    url: Url::parse(&(server.url() + "/content-2.txt")).unwrap(),
                },
            ],
            ..Default::default()
        });

        let work_dir = tempdir().unwrap();
        assert!(importer
            .ensure(
                work_dir.path(),
                &Arguments {
                    working_area: work_dir.path().to_path_buf(),
                    check_ssl_certificates: false,
                    ..Default::default()
                },
            )
            .await
            .unwrap());

        // both content URLs must have been accessed
        content_url_1.assert_async().await;
        content_url_2.assert_async().await;

        let content_1_path = work_dir.path().join("content-1.txt");
        let content_1 = std::fs::read_to_string(content_1_path).unwrap();
        assert!(content_1 == "content-1");

        let content_2_path = work_dir.path().join("a/b/content-2.txt");
        let content_2 = std::fs::read_to_string(content_2_path).unwrap();
        assert!(content_2 == "content-2");
    }

    #[tokio::test]
    pub async fn test_importer_excess_files() {
        let mut server = Server::new_async().await;
        let content_url_1 = server
            .mock("GET", "/content-1.txt")
            .with_body("content-1")
            .with_status(200)
            .create_async()
            .await;

        let content_url_2 = server
            .mock("GET", "/content-2.txt")
            .with_body("content-2")
            .with_status(200)
            .create_async()
            .await;

        let importer = Importer(MultipleRawFiles {
            urls: vec![
                RawFileURLMapping {
                    destination: RelativePathBuf::from_path(Path::new("content-1.txt")).unwrap(),
                    url: Url::parse(&(server.url() + "/content-1.txt")).unwrap(),
                },
                RawFileURLMapping {
                    destination: RelativePathBuf::from_path(Path::new("a/b/content-2.txt"))
                        .unwrap(),
                    url: Url::parse(&(server.url() + "/content-2.txt")).unwrap(),
                },
            ],
            ..Default::default()
        });

        let work_dir = tempdir().unwrap();

        let tmp_dir = work_dir.path();
        let excess_file_path = tmp_dir.join("excess-file.txt");

        std::fs::write(&excess_file_path, b"fuu").unwrap();

        assert!(importer
            .ensure(
                work_dir.path(),
                &Arguments {
                    working_area: work_dir.path().to_path_buf(),
                    check_ssl_certificates: false,
                    ..Default::default()
                },
            )
            .await
            .unwrap());

        // both content URLs must have been accessed
        content_url_1.assert_async().await;
        content_url_2.assert_async().await;

        let content_1_path = work_dir.path().join("content-1.txt");
        let content_1 = std::fs::read_to_string(content_1_path).unwrap();
        assert!(content_1 == "content-1");

        let content_2_path = work_dir.path().join("a/b/content-2.txt");
        let content_2 = std::fs::read_to_string(content_2_path).unwrap();
        assert!(content_2 == "content-2");

        assert!(std::fs::metadata(excess_file_path).is_err());
    }

    #[tokio::test]
    pub async fn test_importer_no_change() {
        let importer = Importer(MultipleRawFiles {
            urls: vec![RawFileURLMapping {
                destination: RelativePathBuf::from_path(Path::new("a/b/content-2.txt")).unwrap(),
                url: Url::parse("http://localhost/fuu/bar").unwrap(),
            }],
            ..Default::default()
        });

        let work_dir = tempdir().unwrap();

        let tmp_dir = work_dir.path();
        let excess_file_path = tmp_dir.join("a/b/content-2.txt");

        std::fs::create_dir_all(excess_file_path.parent().unwrap()).unwrap();
        std::fs::write(&excess_file_path, b"content-2").unwrap();

        assert!(!importer
            .ensure(
                work_dir.path(),
                &Arguments {
                    working_area: work_dir.path().to_path_buf(),
                    check_ssl_certificates: false,
                    ..Default::default()
                },
            )
            .await
            .unwrap());
    }
}
