use std::env;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;

const BINARY_PATH: &str = env!("CARGO_BIN_EXE_lorry");

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
async fn test_repository_creation_workflow() {
    let in_ci = env::var("CI").is_ok();
    let gitlab_url = format!(
        "http://{}:9999/api/v4",
        if in_ci { "docker" } else { "localhost" }
    );
    let config_file = if in_ci {
        "./tests/e2e-configs/basic_test.ci.toml"
    } else {
        "./tests/e2e-configs/basic_test.local.toml"
    };

    let project_name = "lorry";
    let token =
        std::env::var("LORRY_GITLAB_PRIVATE_TOKEN").expect("LORRY_GITLAB_PRIVATE_TOKEN not set");

    // Cleanup before test
    delete_project_if_exists(&gitlab_url, &project_name, &token).await;

    // Start binary as background process
    let child = Arc::new(Mutex::new(
        Command::new(BINARY_PATH)
            .args(&["--config", config_file])
            .spawn()
            .expect("Failed to start binary"),
    ));

    // Verify creation with timeout
    let start = Instant::now();
    let timeout = Duration::from_secs(30);
    let mut created = false;

    while Instant::now().duration_since(start) < timeout {
        if project_exists(&gitlab_url, &project_name, &token).await {
            created = true;
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    let _ = delete_project_if_exists(&gitlab_url, &project_name, &token).await;
    let mut child_guard = child.lock().await;
    child_guard.kill().await.expect("Failed to kill process");

    assert!(created, "Project was not created within timeout");
}

async fn project_exists(gitlab_url: &str, name: &str, token: &str) -> bool {
    let client = reqwest::Client::new();
    let response = client
        .get(&format!("{}/projects/{}%2F{}", gitlab_url, "lorry", name))
        .header("PRIVATE-TOKEN", token)
        .send()
        .await
        .unwrap();

    response.status().is_success()
}

async fn delete_project_if_exists(gitlab_url: &str, name: &str, token: &str) {
    let client = reqwest::Client::new();
    let _ = client
        .delete(&format!("{}/projects/{}%2F{}", gitlab_url, "lorry", name))
        .header("PRIVATE-TOKEN", token)
        .send()
        .await;
}
