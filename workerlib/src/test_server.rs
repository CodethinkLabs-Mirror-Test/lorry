//! Internal server for various integration tests
//!

use std::net::{Ipv4Addr, SocketAddrV4};
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;
use std::{io::Error as IoError, path::PathBuf};

use git2::{Diff, Error as GitError, Repository, RepositoryInitOptions};
use git_server::{Configuration, Server as GitServer};
use tempfile::tempdir;
use tokio::sync::mpsc::channel;
use tokio::sync::Mutex;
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

/// Tracks the number of unit tests using a git server and increments the
/// generated port range based on it.
static RANGE_GENERATOR: LazyLock<Mutex<PortRangeGenerator>> =
    LazyLock::new(|| Mutex::new(PortRangeGenerator::new()));

const TEST_PORT_RANGE: Range<u16> = 10000..20000;
const PORT_INCREMENT: u16 = 500;

pub const DEFAULT_WORKSPACE: &str = "workspace";
const USERNAME: &str = "lorry";
const PASSWORD: &str = "insecure";
const INITIAL_COMMIT_MESSAGE: &str = "Initial Commit\n\nHello World";

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("IO Error: {0}")]
    Io(#[from] IoError),

    #[error("Failed to setup repository: {0}")]
    Git(#[from] GitError),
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

/// Generate a port range for unit tests by specifying the number of git server
/// instances, the range and the start port.
struct PortRangeGenerator {
    num_inst: u16,
    increment: u16,
    range: Range<u16>,
}

impl PortRangeGenerator {
    fn new() -> PortRangeGenerator {
        PortRangeGenerator {
            num_inst: 0,
            increment: PORT_INCREMENT,
            range: TEST_PORT_RANGE,
        }
    }

    fn generate_port_range(&self) -> Range<u16> {
        let lower: u16 = (self.num_inst * self.increment) + self.range.start;
        let upper: u16 = ((self.num_inst + 1) * self.increment) + self.range.start;

        if lower >= self.range.end {
            panic!("Port out of range")
        }

        lower..upper
    }
}

/// Bind a TcpListener to a valid port
async fn bind<T>(port_range: T) -> Option<(String, tokio::net::TcpListener)>
where
    T: std::iter::Iterator<Item = u16>,
{
    for port in port_range {
        let socket = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        match tokio::net::TcpListener::bind(&socket).await {
            Ok(listener) => return Some((socket.to_string(), listener)),
            Err(_) => continue,
        }
    }
    None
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
        // repository init options
        opts.initial_head("main");
        opts.bare(true);

        // create repository
        let repo_dir = test_dir.join(repo.0 .0.clone());
        let repository = Repository::init_opts(repo_dir.as_path(), &opts)?;

        // set git config
        let mut config = repository.config()?;
        config.set_str("user.name", "Lorry")?;
        config.set_str("user.email", "lorry@example.org")?;
        // ensure git allows pushing over http
        config.set_bool("http.receivepack", true)?;

        // create initial git commit
        let mut index = repository.index()?;
        let id = index.write_tree()?;
        let tree = repository.find_tree(id)?;
        let sig = repository.signature()?;
        repository.commit(Some("HEAD"), &sig, &sig, INITIAL_COMMIT_MESSAGE, &tree, &[])?;

        // create test commits
        for (i, diff_contents) in repo.0 .1.iter().enumerate() {
            let id = index.write_tree().unwrap();
            let tree = repository.find_tree(id).unwrap();
            let sig = repository.signature().unwrap();
            let diff = Diff::from_buffer(diff_contents.as_bytes()).unwrap();
            let mut index = repository.apply_to_tree(&tree, &diff, None).unwrap();
            repository.set_index(&mut index).unwrap();

            // get new tree object from update index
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
    // generate port range
    let mut generator = RANGE_GENERATOR.lock().await;
    let port_range = generator.generate_port_range();
    generator.num_inst += 1;
    drop(generator);

    // share selected port with thread
    let (address, listener) = bind(port_range).await.unwrap();
    let address_thread = address.clone();
    let test_dir_thread = test_dir.to_path_buf();
    let (tx, mut rx) = channel::<bool>(1);
    // serve http server in its own thread
    tokio::task::spawn(async move {
        let server = GitServer(Configuration {
            address: address_thread,
            delay: None,
            root: test_dir_thread.to_path_buf(),
            auth: Some((USERNAME.to_string(), PASSWORD.to_string())),
        });
        tx.send(true).await.unwrap();
        server.serve(listener).await.unwrap();
    });
    rx.recv().await.unwrap();
    Ok(address)
}
