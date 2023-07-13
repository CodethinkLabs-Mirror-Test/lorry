use std::{fs, io::Read, time};

use workerlib::{extract_lorry_specs, mirror, Arguments};

#[macro_use]
mod common;

use common::{commit_changes, create_upstream, prep_temp_folder, run_cmd, write_to_file};

#[tokio::test]
async fn update_count() {
    let lorry_dir = prep_temp_folder("lorry_internal");
    let mirror_dir = prep_temp_folder("mirror");

    let developer_dir = prep_temp_folder("dev");
    let upstream_dir = create_upstream(true);

    let repo_name = "test";
    run_cmd(
        developer_dir.path(),
        "git",
        &["clone", upstream_dir.path().to_str().unwrap(), repo_name],
    );

    let developer_repo = developer_dir.path().join(repo_name);

    write_to_file(&developer_repo.join("file"), "First commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);

    let lorry = &extract_lorry_specs(format!(
        "{repo_name}:
    type: git
    url: {}",
        upstream_dir.path().to_str().unwrap()
    ))
    .unwrap()[repo_name];
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
    let _logger_handle = tokio::task::spawn(async move {
        while let Some((_, _)) = rx.recv().await {} //drain the channel
    });
    let args: Arguments = Arguments {
        working_area: lorry_dir.path().to_path_buf(),
        mirror_server_base_url: mirror_dir.path().to_str().unwrap().to_string(),
        pull_only: true,
        verbose_logging: true,
        repack: false,
        keep_multiple_backups: false,
        push_options: vec![],
        check_ssl_certificates: false,
        transmitter: tx,
    };

    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap();

    let mut update_count = String::new();
    fs::OpenOptions::new()
        .read(true)
        .open(
            lorry_dir
                .path()
                .join(repo_name)
                .join("git-b")
                .join("lorry-update-count"),
        )
        .unwrap()
        .read_to_string(&mut update_count)
        .unwrap();
    assert_eq!(update_count, "4\n");

    //if mirrors fail, count shouldn't be updated

    upstream_dir.close().unwrap();

    mirror(repo_name, lorry, &args).await.err();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.err();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.err();
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.err();

    let mut update_count = String::new();
    fs::OpenOptions::new()
        .read(true)
        .open(
            lorry_dir
                .path()
                .join(repo_name)
                .join("git-b")
                .join("lorry-update-count"),
        )
        .unwrap()
        .read_to_string(&mut update_count)
        .unwrap();
    assert_eq!(update_count, "4\n");
}
