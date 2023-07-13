use workerlib::{extract_lorry_specs, mirror, Arguments};

#[macro_use]
mod common;

use common::{commit_changes, create_upstream, prep_temp_folder, run_cmd, write_to_file};

#[tokio::test]
async fn a_b_switching_creates_repos() {
    let lorry_dir = prep_temp_folder("lorry_internal");
    let mirror_dir = prep_temp_folder("mirror");

    let client_dir = prep_temp_folder("client");
    let developer_dir = prep_temp_folder("dev");
    let upstream_dir = create_upstream(true);

    let repo_name = "test";
    run_cmd(
        developer_dir.path(),
        "git",
        &["clone", upstream_dir.path().to_str().unwrap(), repo_name],
    );

    let developer_repo = developer_dir.path().join(repo_name);
    let client_repo = client_dir.path().join(repo_name);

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
        pull_only: false,
        verbose_logging: true,
        repack: false,
        keep_multiple_backups: false,
        push_options: vec![],
        check_ssl_certificates: false,
        transmitter: tx,
    };

    mirror(repo_name, lorry, &args).await.unwrap();

    let mirror_repo_a = lorry_dir.path().join(repo_name).join("git-a");

    let client_a = prep_temp_folder("client_a");
    run_cmd(
        client_a.path(),
        "git",
        &["clone", mirror_repo_a.to_str().unwrap(), repo_name],
    );

    assert_repos_equal!(&developer_repo, client_a.path().join(repo_name));
    run_cmd(
        client_dir.path(),
        "git",
        &[
            "clone",
            mirror_dir.path().join(repo_name).to_str().unwrap(),
            repo_name,
        ],
    );
    assert_repos_equal!(&developer_repo, &client_repo);

    //make a change to the "upstream"
    write_to_file(&developer_repo.join("file"), "Second commit".as_bytes()).unwrap();
    commit_changes(&developer_repo);
    run_cmd(&developer_repo, "git", &["push"]);
    mirror(repo_name, lorry, &args).await.unwrap();
    //these changes should show up in `git-b` but not `git-a`
    run_cmd(client_a.path().join(repo_name), "git", &["pull"]);
    assert_repos_not_equal!(&developer_repo, client_a.path());
    //but they should be on the mirror!
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);

    mirror(repo_name, lorry, &args).await.unwrap();

    //The changes are now in git-a, so should show up in both git-a and the mirror
    run_cmd(client_a.path().join(repo_name), "git", &["pull"]);
    assert_repos_not_equal!(&developer_repo, client_a.path());
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);
}
