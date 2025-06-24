use serial_test::serial;
use std::path::PathBuf;
use tempfile::tempdir;
use testutil::{GitlabMirroringTestBuilder, LocalMirroringTestBuilder};
use workerlib::test_server::{spawn_test_server, TestRepo, CONTROLLER_COMMIT};

mod testutil;

const LOCAL_GITLAB_URL: &str = "http://localhost:9999/api/v4";

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_git_mirror() {
    GitlabMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/git_mirror.toml"))
        .repository("lorry_git_mirror", "lorry")
        .build()
        .run_test(|token| async move {
            testutil::commit_exists(
                LOCAL_GITLAB_URL,
                "lorry_git_mirror",
                "lorry",
                &token,
                "19685b1fe3b6cc8f40e479067be56609b13156c0",
            )
            .await
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_raw_file_mirror() {
    GitlabMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/raw_file_mirror.toml"))
        .repository("lorry_raw_file", "lorry-assets")
        .build()
        .run_test(|token| async move {
            testutil::file_exists(
                LOCAL_GITLAB_URL,
                "lorry_raw_file",
                "lorry-assets",
                &token,
                "lorry-tiny.png",
            )
            .await
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_example() {
    GitlabMirroringTestBuilder::new(PathBuf::from("lorry.example.toml"))
        .repository("lorry", "lorry")
        .repository("raw-assets", "lorry-assets")
        .cwd(PathBuf::from(".."))
        .build()
        .run_test(|token| async move {
            let (first, second) = tokio::join!(
                testutil::commit_exists(
                    LOCAL_GITLAB_URL,
                    "lorry",
                    "lorry",
                    &token,
                    "19685b1fe3b6cc8f40e479067be56609b13156c0",
                ),
                testutil::file_exists(
                    LOCAL_GITLAB_URL,
                    "raw-assets",
                    "lorry-assets",
                    &token,
                    "lorry-tiny.png",
                )
            );
            first && second
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[should_panic]
#[serial]
async fn test_break_on_http2() {
    GitlabMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/break_on_http2.toml"))
        .repository("lorry_break_on_http2", "broken-assets")
        .build()
        .run_test(|token| async move {
            testutil::file_exists(
                LOCAL_GITLAB_URL,
                "lorry_break_on_http2",
                "broken-assets",
                &token,
                "lorry-tiny.png",
            )
            .await
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_local_mirror() {
    LocalMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/local_mirror.toml"))
        .repository("lorry_git_mirror", "lorry")
        .base_dir(PathBuf::from("/tmp/mirrors"))
        .cwd(PathBuf::from("."))
        .build()
        .run_test(|| async move {
            let (first, second) = tokio::join!(
                testutil::local_tag_exists(
                    "/tmp/mirrors",
                    "lorry_git_mirror",
                    "lorry",
                    "v1.0.0",
                    "34b065ea3d4efc90442de6c255c67b0c7ca7d871",
                ),
                testutil::head_matches(
                    "/tmp/mirrors",
                    "lorry_git_mirror",
                    "lorry",
                    "refs/heads/main"
                )
            );
            first && second
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_remote_confgit() {
    let test_dir = tempdir().unwrap().keep();
    let repository = TestRepo((String::from("new"), &[CONTROLLER_COMMIT]));
    spawn_test_server(test_dir, repository);

    GitlabMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/remote_confgit.toml"))
        .repository("lorry_remote_confgit", "lorry")
        .build()
        .run_test(|token| async move {
            let (first, second) = tokio::join!(
                testutil::commit_exists(
                    LOCAL_GITLAB_URL,
                    "lorry",
                    "lorry",
                    &token,
                    "19685b1fe3b6cc8f40e479067be56609b13156c0",
                ),
                testutil::file_exists(
                    LOCAL_GITLAB_URL,
                    "raw-assets",
                    "lorry-assets",
                    &token,
                    "lorry-tiny.png",
                )
            );
            first && second
        })
}
