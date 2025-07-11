use serial_test::serial;
use std::path::{Path, PathBuf};
use testutil::{GitlabMirroringTestBuilder, LocalMirroringTestBuilder};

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
            let repos = [testutil::Repository {
                group_path: "lorry_git_mirror".to_string(),
                project: "lorry".to_string(),
            }];
            let (first, second) = tokio::join!(
                testutil::projects_exist(LOCAL_GITLAB_URL, &repos, &token),
                testutil::commit_exists(
                    LOCAL_GITLAB_URL,
                    "lorry_git_mirror",
                    "lorry",
                    &token,
                    "19685b1fe3b6cc8f40e479067be56609b13156c0",
                )
            );
            first && second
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
            let repos = [testutil::Repository {
                group_path: "lorry_raw_file".to_string(),
                project: "lorry-assets".to_string(),
            }];
            let (first, second) = tokio::join!(
                testutil::projects_exist(LOCAL_GITLAB_URL, &repos, &token),
                testutil::file_exists(
                    LOCAL_GITLAB_URL,
                    "lorry_raw_file",
                    "lorry-assets",
                    &token,
                    "asset.txt",
                )
            );
            first && second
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
            let repos = [
                testutil::Repository {
                    group_path: "lorry".to_string(),
                    project: "lorry".to_string(),
                },
                testutil::Repository {
                    group_path: "raw-assets".to_string(),
                    project: "lorry-assets".to_string(),
                },
            ];
            let (first, second, third) = tokio::join!(
                testutil::projects_exist(LOCAL_GITLAB_URL, &repos, &token),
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
            first && second && third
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
            let repos = [testutil::Repository {
                group_path: "lorry_break_on_http2".to_string(),
                project: "broken-assets".to_string(),
            }];
            testutil::projects_exist(LOCAL_GITLAB_URL, &repos, &token).await
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_email_notifications() {
    GitlabMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/notification_test.toml"))
        .repository("lorry_notification", "broken")
        .timeout(300)
        .build()
        .run_test(|_token| async move { testutil::email_exists().await })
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
            let repo = testutil::Repository {
                group_path: "lorry_git_mirror".to_string(),
                project: "lorry".to_string(),
            };
            let (first, second, third) = tokio::join!(
                testutil::local_repository_exists(Path::new("/tmp/mirrors"), &repo),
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
            first && second && third
        })
        .await;
}

#[tokio::test]
#[ignore = "This is an e2e test, run with --ignored to run it"]
#[serial]
async fn test_interrupt() {
    // This does not test catching an interrupt during a mirror operation.
    GitlabMirroringTestBuilder::new(PathBuf::from("./tests/e2e-configs/interrupt.toml"))
        .repository("interrupt", "lorry")
        .build()
        .run_interrupt_test(|token| async move {
            testutil::commit_exists(
                LOCAL_GITLAB_URL,
                "interrupt",
                "lorry",
                &token,
                "19685b1fe3b6cc8f40e479067be56609b13156c0",
            )
            .await
        })
        .await
}
