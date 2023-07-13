use std::fs;

use workerlib::{extract_lorry_specs, mirror, Arguments};

#[macro_use]
mod common;

use common::{commit_changes, create_upstream, prep_temp_folder, run_cmd, write_to_file};

#[tokio::test]
async fn push_mirror_downstream() {
    //this should result in the reop being psuhed to the downstream
    let upstream_dir = create_upstream(false);

    let first_commit_msg = "First commit";

    write_to_file(
        &upstream_dir.path().join("file"),
        first_commit_msg.as_bytes(),
    )
    .unwrap();

    commit_changes(upstream_dir.path());

    let mirror_dir = prep_temp_folder("downstream_mirroring");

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

    let downstream = prep_temp_folder("my_downstream");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
    let _logger_handle = tokio::task::spawn(async move {
        while let Some((_, _)) = rx.recv().await {} //drain the channel
    });
    let args: Arguments = Arguments {
        working_area: working_area.clone(),
        mirror_server_base_url: downstream.path().to_str().unwrap().to_string(),
        pull_only: false, //We are testing this param
        verbose_logging: true,
        repack: false,
        keep_multiple_backups: false,
        push_options: vec![],
        check_ssl_certificates: false,
        transmitter: tx,
    };

    mirror(repo_name, lorry, &args).await.unwrap();
    //we should see a copy of the repo at `downstream`

    //pull from repo to check the result is equal to the upstream
    let clientside_repo = prep_temp_folder("pushing_client");

    let clientside_dir = clientside_repo.path().join("my_test");
    fs::create_dir(&clientside_dir).unwrap();
    assert!(run_cmd(
        clientside_repo.path(),
        "git",
        &[
            "clone",
            downstream.path().join("test").to_str().unwrap(),
            "my_test"
        ],
    ));
    assert!(clientside_repo.path().read_dir().unwrap().count() > 0);
    assert_repos_equal!(&clientside_dir, upstream_dir.path());
}
