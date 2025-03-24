use futures::future::join_all;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const BINARY_PATH: &str = env!("CARGO_BIN_EXE_lorry");

pub fn start_lorry(config_file: PathBuf, cwd: PathBuf) -> Arc<Mutex<Child>> {
    Arc::new(Mutex::new(
        Command::new(BINARY_PATH)
            .args(&["--config", config_file.to_str().unwrap()])
            .current_dir(cwd)
            .spawn()
            .expect("Failed to start binary"),
    ))
}

async fn project_exists(gitlab_url: &str, repo: &Repository, token: &str) -> bool {
    let client = reqwest::Client::new();
    let response = client
        .get(&format!(
            "{}/projects/{}%2F{}",
            gitlab_url, repo.group_path, repo.project
        ))
        .header("PRIVATE-TOKEN", token)
        .send()
        .await
        .unwrap();

    response.status().is_success()
}

async fn projects_exist(gitlab_url: &str, repos: &Vec<Repository>, token: &str) -> bool {
    join_all(
        repos
            .into_iter()
            .map(|r| project_exists(gitlab_url, r, token)),
    )
    .await
    .into_iter()
    .all(|x| x)
}

async fn delete_project_if_exists(gitlab_url: &str, repo: &Repository, token: &str) {
    let client = reqwest::Client::new();
    let _ = client
        .delete(&format!(
            "{}/projects/{}%2F{}",
            gitlab_url, repo.group_path, repo.project
        ))
        .header("PRIVATE-TOKEN", token)
        .send()
        .await;
}

async fn delete_projects_if_exist(gitlab_url: &str, repos: &Vec<Repository>, token: &str) {
    join_all(
        repos
            .into_iter()
            .map(|r| delete_project_if_exists(gitlab_url, r, token)),
    )
    .await;
}

struct Repository {
    pub group_path: String,
    pub project: String,
}

pub struct MirroringTest {
    repos: Vec<Repository>,
    gitlab_url: String,
    config_file: PathBuf,
    cwd: PathBuf,
}

impl MirroringTest {
    pub async fn run_test<Fut>(self, inner_closure: impl Fn(String) -> Fut)
    where
        Fut: Future<Output = bool>,
    {
        let token = std::env::var("LORRY_GITLAB_PRIVATE_TOKEN")
            .expect("LORRY_GITLAB_PRIVATE_TOKEN not set");

        // Cleanup before test
        delete_projects_if_exist(&self.gitlab_url, &self.repos, &token).await;

        // Start binary as background process
        let child = start_lorry(self.config_file, self.cwd);

        // Verify creation with timeout
        let start = Instant::now();
        let timeout = Duration::from_secs(30);
        let mut created = false;
        let mut commit_present = false;

        while Instant::now().duration_since(start) < timeout {
            if projects_exist(&self.gitlab_url, &self.repos, &token).await {
                created = true;

                let start_inner = Instant::now();
                let timeout_inner = Duration::from_secs(30);

                while Instant::now().duration_since(start_inner) < timeout_inner {
                    if inner_closure(token.clone()).await {
                        commit_present = true;
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }

                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }

        delete_projects_if_exist(&self.gitlab_url, &self.repos, &token).await;
        let mut child_guard = child.lock().await;
        child_guard.kill().await.expect("Failed to kill process");

        assert!(created, "Project was not created within timeout");
        assert!(commit_present, "Expected commit not created");
    }
}

pub struct MirroringTestBuilder {
    repos: Vec<Repository>,
    gitlab_url: Option<String>,
    config_file: PathBuf,
    cwd: Option<PathBuf>,
}

#[allow(dead_code)]
impl MirroringTestBuilder {
    pub fn new(conf: PathBuf) -> MirroringTestBuilder {
        MirroringTestBuilder {
            repos: Vec::new(),
            gitlab_url: None,
            config_file: conf,
            cwd: None,
        }
    }

    pub fn repository(mut self, group_path: &str, project_name: &str) -> MirroringTestBuilder {
        self.repos.push(Repository {
            group_path: group_path.to_string(),
            project: project_name.to_string(),
        });
        self
    }

    pub fn gitlab_url(mut self, url: &str) -> MirroringTestBuilder {
        self.gitlab_url = Some(String::from(url));
        self
    }

    pub fn cwd(mut self, dir: PathBuf) -> MirroringTestBuilder {
        self.cwd = Some(dir);
        self
    }

    pub fn build(self) -> MirroringTest {
        MirroringTest {
            repos: self.repos,
            gitlab_url: self
                .gitlab_url
                .unwrap_or(String::from("http://localhost:9999/api/v4")),
            config_file: self.config_file,
            cwd: self.cwd.unwrap_or(PathBuf::from(".")),
        }
    }
}

pub async fn commit_exists(
    gitlab_url: &str,
    group: &str,
    project: &str,
    token: &str,
    commit_id: &str,
) -> bool {
    let client = reqwest::Client::new();
    let response = client
        .get(&format!(
            "{}/projects/{}%2F{}/repository/commits/{}",
            gitlab_url, group, project, commit_id
        ))
        .header("PRIVATE-TOKEN", token)
        .send()
        .await
        .unwrap();

    response.status().is_success()
}

pub async fn file_exists(
    gitlab_url: &str,
    group: &str,
    project: &str,
    token: &str,
    filename: &str,
) -> bool {
    let client = reqwest::Client::new();
    let response = client
        .get(&format!(
            "{}/projects/{}%2F{}/repository/files/{}?ref=main",
            gitlab_url, group, project, filename
        ))
        .header("PRIVATE-TOKEN", token)
        .send()
        .await
        .unwrap();

    response.status().is_success()
}
