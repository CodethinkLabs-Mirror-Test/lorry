//! Internal server for various integration tests
//!

use std::path::Path;
use std::{io::Error as IoError, path::PathBuf};

use git2::{Diff, Error as GitError, Repository, RepositoryInitOptions};
use git_server::{Configuration, Server as GitServer};
use port_check::free_local_port;
use tempfile::tempdir;
use tokio::sync::mpsc::channel;
use url::Url;

use crate::git_config::Config;
use crate::workspace::Workspace;

pub const EXAMPLE_COMMIT: &str = r#"
diff --git a/world.txt b/world.txt
new file mode 100644
index 0000000..4a881d8
--- /dev/null
+++ b/world.txt
@@ -0,0 +1 @@
+Hello
"#;

pub const CONTROLLER_COMMIT: &str = r#"
diff --git a/lorry-controller.conf b/lorry-controller.conf
new file mode 100644
index 0000000..ebe44b7
--- /dev/null
+++ b/lorry-controller.conf
@@ -0,0 +1,11 @@
+[
+	{
+		"type": "lorries",
+		"interval": "PT1M",
+		"timeout": "PT1M",
+		"prefix": "lorry_remote_confgit",
+		"globs": [
+			"lorry.yaml"
+		]
+	},
+]
"#;

pub const DEFAULT_WORKSPACE: &str = "workspace";
const USERNAME: &str = "lorry";
const PASSWORD: &str = "insecure";
const INITIAL_COMMIT_MESSAGE: &str = "Initial Commit\n\nHello World";

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("IO Error: {0}")]
    IoError(#[from] IoError),

    #[error("Failed to setup repository: {0}")]
    GitError(#[from] GitError),
}

/// Set up a default unit test environment.
///
/// If you have special requirements for any of the functionality in
/// the TestBuilder you should define it separately.
///
/// # Example
///
/// The TestBuilder provides
/// * Directory in `/tmp` that serves as Lorry's working directory
/// * A test repository that can be pushed to Lorry's mirror server
/// * Git configuration for git related operations e.g. Git binaries
/// * A mock [Workspace] an intermidiary location on disk for holding git
///   objects and raw files for mirrors
pub struct TestBuilder {
    pub dir: PathBuf,
    pub test_repo: Option<TestRepo>,
    pub git_config: Option<PathBuf>,
    pub workspace: Option<Workspace>,
}

impl Default for TestBuilder {
    fn default() -> Self {
        TestBuilder {
            // Note: Running cargo test currently adds ~2.3MB to /tmp if you
            // do not want the directories to persist change this line to
            // `tempdir().unwrap().path().to_pathbuf()` or similar.
            dir: tempdir().unwrap().keep(),
            test_repo: None,
            git_config: None,
            workspace: None,
        }
    }
}

impl TestBuilder {
    /// Initialise a test repository
    pub fn test_repo(mut self, test_repo: &str) -> Self {
        self.test_repo = Some(TestRepo((
            String::from(test_repo),
            vec![EXAMPLE_COMMIT.to_string()],
        )));
        self
    }

    /// Initialise a mock git configuration
    pub fn git_config(mut self) -> Self {
        let path = self.dir.join("gitconfig");
        Config(path.to_path_buf())
            .setup(
                ("Lorry", "hello@example.org"),
                1,
                false,
                Some("HTTP/1.1"),
                Path::new("/dev/null"),
                None,
            )
            .expect("Failed to set up git config");
        self.git_config = Some(path);
        self
    }

    /// Initialise a mock workspace
    pub fn workspace(mut self, workspace: &str) -> Self {
        let workspace = if matches!(workspace, DEFAULT_WORKSPACE) {
            Workspace(self.dir.join(DEFAULT_WORKSPACE).to_path_buf())
        } else {
            Workspace::new(&self.dir.join("workspace"), workspace)
        };
        workspace
            .init_if_missing(false, true)
            .expect("Failed to set up workspace");
        self.workspace = Some(workspace);
        self
    }
}

// Represents a named repository with an array of commits applied within
#[derive(Clone)]
pub struct TestRepo(pub (String, Vec<String>));

impl TestRepo {
    pub fn address(&self, addr: &str) -> Url {
        Url::parse(format!("http://{}:{}@{}/{}", USERNAME, PASSWORD, addr, self.0 .0).as_str())
            .unwrap()
    }
}

/// Initialize the test dir with a vector or repositories and return a
/// GitServer ready to serve them. The test_dir should be deleted after the
/// test has been completed. The GitServer is expected to run in its own
/// thread setup by the test caller.
pub async fn spawn_test_server(
    test_dir: &Path,
    repositories: &[TestRepo],
) -> Result<String, Error> {
    for repo in repositories {
        let mut opts = RepositoryInitOptions::new();
        opts.initial_head("main");
        opts.bare(true);
        let repo_dir = test_dir.join(repo.0 .0.clone());
        let repository = Repository::init_opts(repo_dir.as_path(), &opts)?;
        let mut config = repository.config()?;
        config.set_str("user.name", "Lorry")?;
        config.set_str("user.email", "lorry@example.org")?;
        // ensure git allows pushing over http
        config.set_bool("http.receivepack", true)?;
        let mut index = repository.index()?;
        let id = index.write_tree()?;
        let tree = repository.find_tree(id)?;
        let sig = repository.signature()?;
        repository.commit(Some("HEAD"), &sig, &sig, INITIAL_COMMIT_MESSAGE, &tree, &[])?;
        for (i, diff_contents) in repo.0 .1.iter().enumerate() {
            let id = index.write_tree().unwrap();
            let tree = repository.find_tree(id).unwrap();
            let sig = repository.signature().unwrap();
            let diff = Diff::from_buffer(diff_contents.as_bytes()).unwrap();
            let mut index = repository.apply_to_tree(&tree, &diff, None).unwrap();
            repository.set_index(&mut index).unwrap();
            let id = index.write_tree().unwrap();
            let tree = repository.find_tree(id).unwrap();
            let head = repository.head().unwrap();
            let last_commit = head.peel_to_commit().unwrap();
            repository.commit(
                Some("HEAD"),
                &sig,
                &sig,
                format!("Test Commit: {}/{}", i + 1, repo.0 .1.len()).as_str(),
                &tree,
                &[&last_commit],
            )?;
        }
    }
    // let free_port = free_local_port().unwrap();
    let address = format!("127.0.0.1:9999");
    let address_thread = address.clone();
    let test_dir_thread = test_dir.to_path_buf();
    let (tx, mut rx) = channel::<bool>(1);
    tokio::task::spawn(async move {
        let server = GitServer(Configuration {
            address: address_thread,
            delay: None,
            root: test_dir_thread.to_path_buf(),
            auth: Some((USERNAME.to_string(), PASSWORD.to_string())),
        });
        tx.send(true).await.unwrap();
        server.serve().await.unwrap();
    });
    rx.recv().await.unwrap();
    Ok(address)
}

// pub async fn spawn_server_remote_confgit(test_dir: &Path) -> Result<(), Error> {
//     // spawn repository
//     // create lorry-controller.conf file
//     // apply to index
//     // create tree
//     // commit
//     let mut opts = RepositoryInitOptions::new();
//     opts.initial_head("main");
//     opts.bare(true);
//     let repo_dir = test_dir;
//     let repository = Repository::init_opts(repo_dir, &opts)?;
//     let mut config = repository.config()?;
//     config.set_str("user.name", "Lorry")?;
//     config.set_str("user.email", "lorry@example.org")?;
//     config.set_bool("http.receivepack", true)?;

//     File::create(test_dir.join("lorry-controller.conf"))?;
//     let mut index = repository.index()?;
//     index.add_path(&test_dir.join("lorry-controller.conf"))?;

//     let id = index.write_tree()?;

//     let sig = repository.signature()?;

//     repository.commit(Some("HEAD"), &sig, &sig, "Commit", &tree, &[&last_commit]);
//     Ok(())
// }
