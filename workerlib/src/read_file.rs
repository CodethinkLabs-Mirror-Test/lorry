//!
//! Read string from a repository
//!

use std::path::Path;

use git2::Repository;

use crate::workspace::Workspace;

/// Read a single file as a UTF-8 string from a repository workspace
pub fn read_file(workspace: &Workspace, path: &Path) -> Result<Option<String>, git2::Error> {
    let repository = if workspace.is_bare() {
        &Repository::open_bare(workspace.repository_path())?
    } else {
        &Repository::open(workspace.repository_path())?
    };
    let head = repository.head()?;
    let commit = repository.find_commit(head.target().unwrap())?;
    let tree = commit.tree()?;
    match tree.get_path(path).ok() {
        Some(entry) => {
            let object = entry.to_object(repository)?;
            let blob = object.as_blob().unwrap();
            let content = String::from_utf8_lossy(blob.content());
            Ok(Some(content.to_string()))
        }
        None => Ok(None),
    }
}
