use std::{fs, time};

use workerlib::{extract_lorry_specs, mirror, Arguments};

#[macro_use]
mod common;

use common::{commit_changes, create_upstream, prep_temp_folder, write_to_file};

#[tokio::test]
async fn keep_multiple_backups_off() {
    let upstream_dir = create_upstream(false);

    let first_commit_msg = "First commit";

    write_to_file(
        &upstream_dir.path().join("file"),
        first_commit_msg.as_bytes(),
    )
    .unwrap();

    commit_changes(upstream_dir.path());

    let mirror_dir = prep_temp_folder("a_b_switching");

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
        keep_multiple_backups: false, //testing this parameter
        push_options: vec![],
        check_ssl_certificates: false,
        transmitter: tx,
    };

    //The sleep calls are required, because otherwise the backup folders will have the same timstamp, and this will cause a crash becuase lorry attempts to rername them to the sanme name
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    //git-a and git-b directories should be set up

    let mirror_local_dirname = working_area.join(repo_name.replace('/', "_"));

    assert_eq!(
        2,
        mirror_local_dirname
            .read_dir()
            .unwrap()
            .collect::<Vec<_>>()
            .len(),
    ); // we should have just the A and B folders, and no backup folders
}
