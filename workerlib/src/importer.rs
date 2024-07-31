use std::collections::BTreeMap;
use std::fmt::Debug;
use std::io::Error as IoError;
use std::path::Path;

use crate::download::FileDownloadError;
use crate::Arguments;
use crate::{
    download::download_file,
    lorry_specs::{MultipleRawFiles, RawFileURLMapping},
};

use relative_path::{Component, RelativePathBuf};
use walkdir::{Error as WalkDirError, WalkDir};

/// List of files to ignore when deleting data from the working directory
const IGNORE_FILES: &[&str] = &[".gitattributes"];

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Download error: {0}")]
    Download(#[from] FileDownloadError),
    #[error("FS error: {0}")]
    FS(#[from] WalkDirError),
    #[error("IO Error: {0}")]
    Io(#[from] IoError),
    #[error("Filename cannot be inferred from path: {0}")]
    InvalidFileName(String),
    /// Parent paths e.g. a/b/../../../../etc/passwd are prohibited since they
    /// could escape the working directory of the improter.
    #[error("Parent paths are prohibited: {0}")]
    ParentPathsProhibited(String),
}
/// Either a remote URL or a local file
enum FileEntry {
    Metadata(std::fs::Metadata),
    Remote(url::Url),
}

/// Not actually a tree but a map of file system entries
struct FileTree(BTreeMap<RelativePathBuf, FileEntry>);

impl Debug for FileTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (key, entry) in self.0.iter() {
            match entry {
                FileEntry::Metadata(metadata) => {
                    writeln!(f, "{}: {:?}", key, metadata.file_type())?;
                }
                FileEntry::Remote(url) => {
                    writeln!(f, "{}: {:?}", key, url.to_string())?;
                }
            }
        }
        Ok(())
    }
}

/// FileTrees is considered equal when both trees contain the same files based
/// on name only.
/// TODO: We need to implement SHA verification here as well
impl PartialEq for FileTree {
    fn eq(&self, other: &Self) -> bool {
        if self.0.len() != other.0.len() {
            return false;
        }
        for key in other.0.keys() {
            if !self.0.contains_key(key) {
                return false;
            }
        }
        true
    }
}

impl FileTree {
    /// Create a FileTree from the local file system
    pub fn from_path(path: &Path) -> Result<FileTree, Error> {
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
            if metadata.is_dir() {
                // directories are ignored
                continue;
            }
            let entry_path = entry.into_path();
            let stripped =
                RelativePathBuf::from_path(entry_path.strip_prefix(path).unwrap()).unwrap();
            if IGNORE_FILES.contains(&stripped.as_str()) {
                continue;
            }
            tree.insert(stripped.normalize(), FileEntry::Metadata(metadata.clone()));
        }
        Ok(FileTree(tree))
    }

    /// Create a FileTree from an array of URL mappings.
    pub fn from_urls(files: &[RawFileURLMapping]) -> Result<FileTree, Error> {
        let mut tree: BTreeMap<RelativePathBuf, FileEntry> = BTreeMap::new();
        for file_entry in files {
            // relative parent paths are prohibited since they could escape the
            // working directory.
            if file_entry
                .destination
                .components()
                .any(|component| matches!(component, Component::ParentDir))
            {
                return Err(Error::ParentPathsProhibited(
                    file_entry.destination.to_string(),
                ));
            }

            let url_path = Path::new(file_entry.url.path());
            let file_name = url_path.file_name().map_or(
                Err(Error::InvalidFileName(file_entry.url.path().to_string())),
                |name| Ok(name.to_string_lossy()),
            )?;
            let mut target_path = file_entry.destination.clone();
            target_path.push(&file_name.to_string());
            tree.insert(
                target_path.normalize(),
                FileEntry::Remote(file_entry.url.clone()),
            );
        }
        Ok(FileTree(tree))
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
        tracing::debug!("Current local file tree: {:?}", current_tree);
        let desired_tree = FileTree::from_urls(self.0.urls.as_slice())?;
        tracing::debug!("Desired file tree: {:?}", desired_tree);
        if current_tree.eq(&desired_tree) {
            return Ok(false);
        }
        let mut modified = false;
        for (relative_path, entry) in current_tree.0 {
            if IGNORE_FILES.contains(&relative_path.to_string().as_str()) {
                tracing::debug!("Ignoring file: {:?}", relative_path);
                continue;
            };
            if !desired_tree.0.contains_key(&relative_path) {
                let absolute_path = relative_path.to_path(work_dir);
                match entry {
                    FileEntry::Metadata(metadata) => {
                        tracing::debug!("Removing file: {:?}", absolute_path);
                        if metadata.is_file() || metadata.is_symlink() {
                            tokio::fs::remove_file(absolute_path).await?;
                            modified = true;
                        } else if metadata.is_dir() {
                            // directories not considered
                        }
                    }
                    FileEntry::Remote(_) => unreachable!(),
                }
            }
        }

        for (relative_path, entry) in &desired_tree.0 {
            match entry {
                FileEntry::Metadata(_) => unreachable!(),
                FileEntry::Remote(url) => {
                    // ensure that relative path components e.g. fuu/../../bar
                    // cannot escape the work directory.
                    let resolved_path = relative_path.to_path(work_dir);
                    if tokio::fs::metadata(&resolved_path).await.is_ok() {
                        // file already exists, nothing to do
                        continue;
                    }
                    if let Some(parent_dir) = relative_path.parent() {
                        tokio::fs::create_dir_all(parent_dir.to_path(work_dir)).await?;
                    }
                    tracing::info!("Downloading remote file: {:?}", resolved_path);
                    download_file(&resolved_path, url, false, args).await?;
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

    #[test]
    pub fn test_importer_file_tree() {
        let work_dir = tempdir().unwrap();
        let fs_dir = work_dir.path();
        let target_file = fs_dir.join("fuu/bar/a.txt");
        std::fs::create_dir_all(fs_dir.join("fuu/bar")).unwrap();
        std::fs::write(target_file, "hello".as_bytes()).unwrap();
        let fs_tree = FileTree::from_path(work_dir.path()).unwrap();
        let remote_tree = FileTree::from_urls(&[RawFileURLMapping {
            destination: RelativePathBuf::from_path(Path::new("fuu/bar")).unwrap(),
            url: Url::parse("http://example.org/some/random/path/a.txt").unwrap(),
        }])
        .unwrap();
        assert!(fs_tree.eq(&remote_tree));
    }

    #[test]
    pub fn test_importer_parent_path() {
        assert!(FileTree::from_urls(&[RawFileURLMapping {
            destination: RelativePathBuf::from_path(Path::new("../../etc/passwd")).unwrap(),
            url: Url::parse("http://example.org/some/random/path/a.txt").unwrap(),
        }])
        .is_err_and(|e| matches!(e, Error::ParentPathsProhibited(_))))
    }

    ///
    /// Desired file file structure within the repository is:
    /// test/content-1.txt
    /// a/b/content-2.txt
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
                    destination: RelativePathBuf::from_path(Path::new("test")).unwrap(),
                    url: Url::parse(&(server.url() + "/content-1.txt")).unwrap(),
                },
                RawFileURLMapping {
                    destination: RelativePathBuf::from_path(Path::new("a/b")).unwrap(),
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

        let content_1_path = work_dir.path().join("test/content-1.txt");
        let content_1 = std::fs::read_to_string(content_1_path).unwrap();
        assert!(content_1 == "content-1");

        let content_2_path = work_dir.path().join("a/b/content-2.txt");
        let content_2 = std::fs::read_to_string(content_2_path).unwrap();
        assert!(content_2 == "content-2");
    }

    /// Desired file file structure within the repository is:
    /// test/content-1.txt
    /// a/b/content-2.txt
    ///
    /// The initial content of the repository is:
    /// excess-file.txt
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
                    destination: RelativePathBuf::from_path(Path::new("content")).unwrap(),
                    url: Url::parse(&(server.url() + "/content-1.txt")).unwrap(),
                },
                RawFileURLMapping {
                    destination: RelativePathBuf::from_path(Path::new("a/b")).unwrap(),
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

        let content_1_path = work_dir.path().join("content/content-1.txt");
        let content_1 = std::fs::read_to_string(content_1_path).unwrap();
        assert!(content_1 == "content-1");

        let content_2_path = work_dir.path().join("a/b/content-2.txt");
        let content_2 = std::fs::read_to_string(content_2_path).unwrap();
        assert!(content_2 == "content-2");

        assert!(std::fs::metadata(excess_file_path).is_err());
    }

    /// Verify that importer successfully detects no files have changed and
    /// thus no commit is required.
    #[tokio::test]
    pub async fn test_importer_no_change() {
        let importer = Importer(MultipleRawFiles {
            urls: vec![RawFileURLMapping {
                destination: RelativePathBuf::from_path(Path::new("a/b")).unwrap(),
                url: Url::parse("http://example.org/fuu/bar/content-2.txt").unwrap(),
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

    /// Test to ensure key names are normalized
    #[tokio::test]
    pub async fn test_importer_normalized_key_names() {
        let work_dir = tempdir().unwrap();
        let tmp_dir = work_dir.path();
        let excess_file_path = tmp_dir.join("content-2.txt");
        std::fs::create_dir_all(excess_file_path.parent().unwrap()).unwrap();
        std::fs::write(&excess_file_path, b"content-2").unwrap();

        // this file should not be considered
        let git_attributes_file_path = tmp_dir.join(".gitattributes");
        std::fs::create_dir_all(git_attributes_file_path.parent().unwrap()).unwrap();
        std::fs::write(&git_attributes_file_path, b"attributes content").unwrap();

        let fs_tree = &FileTree::from_path(tmp_dir).unwrap();
        let desired_tree = &FileTree::from_urls(&[RawFileURLMapping {
            destination: RelativePathBuf::from_path(Path::new(".")).unwrap(),
            url: Url::parse("http://example.org/content-2.txt").unwrap(),
        }])
        .unwrap();

        println!("Local:\n{:?}", fs_tree);
        println!("Desired:\n{:?}", desired_tree);

        assert!(fs_tree == desired_tree);
    }
}
