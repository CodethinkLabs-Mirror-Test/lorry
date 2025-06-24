//!
//! Test server
//!

use std::{fs::File, path::Path};

use git2::{Error as GitError, Repository, RepositoryInitOptions};

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Failed to setup repository: {0}")]
    GitError(#[from] GitError),
}

pub async fn spawn_server(test_dir: &Path) -> Result<String, Error> {
    let mut opts = RepositoryInitOptions::new();
    opts.initial_head("main");
    opts.bare(true);
    let repo_dir = test_dir;
    let repository = Repository::init_opts(repo_dir, &opts)?;

    let mut config = repository.config()?;
    config.set_str("user.name", "Lorry")?;
    config.set_str("user.email", "lorry@example.org")?;
    // ensure git allows pushing over http
    config.set_bool("http.receivepack", true)?;

    let file = File::create(repo_dir.join("lorry-controller.conf"))?;
    let mut index = repository.index()?;
    let id = index.write_tree()?;
    let tree = repository.find_tree(id)?;
    let diff = repository.diff_tree_to_workdir(Some(&tree), None)?;
    repository.apply_to_tree(&tree, &diff, None)?;

    Ok(())
}
