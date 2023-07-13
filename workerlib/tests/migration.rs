use std::{fs, io::Read};

use workerlib::{extract_lorry_specs, mirror, Arguments};

#[macro_use]
mod common;

use common::{commit_changes, create_upstream, prep_temp_folder, run_cmd, write_to_file};

#[tokio::test]
async fn migration() {
    let upstream_dir = create_upstream(false);
    let first_commit_msg = "First commit";

    write_to_file(
        &upstream_dir.path().join("file"),
        first_commit_msg.as_bytes(),
    )
    .unwrap();

    commit_changes(upstream_dir.path());

    let mirror_dir = prep_temp_folder("mirror_that_will_migrate");

    let repo_name = "test";
    let lorry = &extract_lorry_specs(format!(
        "test:
    type: git
    url: {}",
        upstream_dir.path().to_str().unwrap()
    ))
    .unwrap()[repo_name];

    let working_area = mirror_dir.path().join("working_dir");
    fs::create_dir(&working_area).unwrap();

    //pretend we are some other mirrroring system, pull the upstream down
    run_cmd(
        &working_area,
        "git",
        &["clone", upstream_dir.path().to_str().unwrap(), "my_test"],
    );

    let second_commit_msg = "Second commit";
    //make a change to the "upstream" and verify it is copied across
    write_to_file(
        &upstream_dir.path().join("file"),
        second_commit_msg.as_bytes(),
    )
    .unwrap();

    commit_changes(upstream_dir.path());

    assert!(run_cmd(working_area.join("my_test"), "git", &["pull"]));

    //we now move to using lorry, so we expect to see the repo migrated to have a git-a and git-b repo!

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
    let _logger_handle = tokio::task::spawn(async move {
        while let Some((_, _)) = rx.recv().await {} //drain the channel
    });
    let args: Arguments = Arguments {
        working_area: working_area.clone(),
        mirror_server_base_url: "".to_string(),
        pull_only: true,
        verbose_logging: true,
        repack: false,
        keep_multiple_backups: false,
        push_options: vec![],
        check_ssl_certificates: false,
        transmitter: tx,
    };

    mirror(repo_name, lorry, &args).await.unwrap();

    assert!(working_area.join("test").join("git-a").exists());

    assert!(!working_area.join("test").join("git").exists());

    assert!(!working_area.join("test").join("git-b").exists());

    let mut update_count = String::new();
    fs::OpenOptions::new()
        .read(true)
        .open(
            working_area
                .join("test")
                .join("git-a")
                .join("lorry-update-count"),
        )
        .unwrap()
        .read_to_string(&mut update_count)
        .unwrap();
    assert_eq!(update_count, "1\n");

    //verifyy the repos are equal
    let clientside_repo = prep_temp_folder("migration_client");

    let clientside_dir = clientside_repo.path().join("my_test");
    assert!(run_cmd(
        &clientside_repo,
        "git",
        &[
            "clone",
            working_area.join("test").join("git-a").to_str().unwrap(),
            "my_test",
        ],
    ));

    println!(
        "{:?}",
        clientside_repo
            .path()
            .join("my_test")
            .read_dir()
            .unwrap()
            .collect::<Vec<_>>()
    );

    assert_repos_equal!(&clientside_dir, upstream_dir.path());
}
