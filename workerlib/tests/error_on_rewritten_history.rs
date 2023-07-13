use workerlib::{extract_lorry_specs, mirror, Arguments};

#[macro_use]
mod common;

use common::{commit_changes, create_upstream, prep_temp_folder, run_cmd, write_to_file};

#[tokio::test]
async fn error_on_rewritten_history() {
    //create the upstream repo.
    //Mirror the upstream repo
    //create a long git history for upstream that is mirrored on the downstream
    //then, force push a commit that deletes some of that history
    //then, try to mirror. This should fail, and the mirror repo should be kept intact
    let lorry_dir = prep_temp_folder("lorry_internal");
    let mirror_dir = prep_temp_folder("mirror");

    let client_dir = prep_temp_folder("client");
    let developer_dir = prep_temp_folder("dev");
    let force_pusher_dir = prep_temp_folder("force_pusher");
    let upstream_dir = create_upstream(true);
    run_cmd(
        developer_dir.path(),
        "git",
        &["clone", upstream_dir.path().to_str().unwrap(), "test"],
    );
    run_cmd(
        force_pusher_dir.path(),
        "git",
        &["clone", upstream_dir.path().to_str().unwrap(), "test"],
    );

    let developer_repo = developer_dir.path().join("test");
    let force_pusher_repo = force_pusher_dir.path().join("test");
    let client_repo = client_dir.path().join("test");

    write_to_file(&developer_repo.join("file"), "First commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);

    let repo_name = "test";
    let lorry = &extract_lorry_specs(format!(
        "test:
    type: git
    url: {}",
        upstream_dir.path().to_str().unwrap(),
    ))
    .unwrap()[repo_name];

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
    let _logger_handle = tokio::task::spawn(async move {
        while let Some((_, _)) = rx.recv().await {} //drain the channel
    });
    let args: Arguments = Arguments {
        working_area: lorry_dir.path().to_path_buf(),
        mirror_server_base_url: mirror_dir.path().to_str().unwrap().to_string(),
        pull_only: false,
        verbose_logging: true,
        repack: false,
        keep_multiple_backups: false,
        push_options: vec![],
        check_ssl_certificates: false,
        transmitter: tx,
    };

    mirror(repo_name, lorry, &args).await.unwrap();

    run_cmd(
        client_dir.path(),
        "git",
        &[
            "clone",
            mirror_dir.path().join("test").to_str().unwrap(),
            "test",
        ],
    );

    assert_repos_equal!(&developer_repo, &client_repo);

    write_to_file(&developer_repo.join("file"), "Second commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);
    mirror(repo_name, lorry, &args).await.unwrap();

    write_to_file(&developer_repo.join("file"), "Third commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);
    mirror(repo_name, lorry, &args).await.unwrap();

    run_cmd(&client_repo, "git", &["pull"]);

    write_to_file(&developer_repo.join("file"), "Fourth commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);
    mirror(repo_name, lorry, &args).await.unwrap();
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);

    write_to_file(&developer_repo.join("file"), "Fifth commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);
    mirror(repo_name, lorry, &args).await.unwrap();

    write_to_file(&force_pusher_repo.join("file"), "Third commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push", "--force"]);
    mirror(repo_name, lorry, &args).await.unwrap();

    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);
    assert_repos_not_equal!(&force_pusher_repo, &client_repo);
    assert_repos_not_equal!(&force_pusher_repo, &developer_repo);
    mirror(repo_name, lorry, &args).await.unwrap();
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);
    assert_repos_not_equal!(&force_pusher_repo, &client_repo);
    assert_repos_not_equal!(&force_pusher_repo, &developer_repo);
    mirror(repo_name, lorry, &args).await.unwrap();
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);
    assert_repos_not_equal!(&force_pusher_repo, &client_repo);
    assert_repos_not_equal!(&force_pusher_repo, &developer_repo);
}
