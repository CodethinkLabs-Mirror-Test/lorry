use core::time;

use workerlib::{extract_lorry_specs, mirror, Arguments, MirroringError};

#[macro_use]
mod common;

use common::{
    commit_changes, create_upstream, prep_temp_folder, run_cmd,
    write_to_file,
};

#[tokio::test]
async fn a_b_switching_preserves_a_repo() {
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

    mirror(repo_name, lorry, &args).await.unwrap(); //creates git-a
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
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap(); //creates git-b
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap(); //overwrites git-a
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);
    tokio::time::sleep(time::Duration::from_secs(1)).await;
    mirror(repo_name, lorry, &args).await.unwrap(); //overwrites git-b
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);

    let internal_repo_a = lorry_dir.path().join("test").join("git-a");
    let internal_repo_b = lorry_dir.path().join("test").join("git-b");

    let bkup_a = prep_temp_folder("bkup_a");
    assert!(run_cmd(
        bkup_a.path(),
        "git",
        &["clone", internal_repo_a.to_str().unwrap(),],
    ));
    let bkup_b = prep_temp_folder("bkup_b");
    assert!(run_cmd(
        bkup_b.path(),
        "git",
        &["clone", internal_repo_b.to_str().unwrap(),],
    ));

    let mirror_repo_backup = lorry_dir.path().join("test").join("git-post-fail");
    assert!(!mirror_repo_backup.exists());

    //delete the upstream. This will create errors anytime we try to mirror
    upstream_dir.close().unwrap();

    let bkup_a_repo = bkup_a.path().join("git-a");
    let bkup_b_repo = bkup_b.path().join("git-b");

    assert_repos_equal!(&bkup_a_repo, &bkup_b_repo);
    assert_repos_equal!(&bkup_a_repo, &developer_repo);
    assert_repos_equal!(&developer_repo, &bkup_b_repo);
    assert_repos_equal!(&internal_repo_a, &internal_repo_b);

    //this should fail to mirror to git-a.
    assert!(match mirror(repo_name, lorry, &args).await {
        Ok(_) => false,
        Err(e) => matches!(e, MirroringError::GitMirrorFailed(_)),
    });
    run_cmd(&client_repo, "git", &["pull"]);
    assert_repos_equal!(&developer_repo, &client_repo);

    assert!(mirror_repo_backup.exists());
    assert!(!internal_repo_a.exists());
    assert_repos_not_equal!(&mirror_repo_backup, &internal_repo_b);

    assert!(!run_cmd(&bkup_a_repo, "git", &["pull"]));
    assert!(run_cmd(&bkup_b_repo, "git", &["pull"]));
    // verify b is as it was before
    assert_repos_equal!(&developer_repo, &bkup_b_repo);

    //try to mirror again, and results should be the same: b is unchanged, a is nonexistent
    //git-a no longer exists, we can't compare to it. We just want to make sure git-b is preserved
    assert!(!internal_repo_a.exists());
    assert_repos_equal!(&developer_repo, &bkup_b_repo);
    assert!(match mirror(repo_name, lorry, &args).await {
        Ok(_) => false,
        Err(e) => matches!(e, MirroringError::GitMirrorFailed(_)),
    });
    run_cmd(&client_repo, "git", &["pull"]);

    assert!(!run_cmd(&bkup_a_repo, "git", &["pull"]));
    assert!(run_cmd(&bkup_b_repo, "git", &["pull"]));
    assert!(run_cmd(&client_repo, "git", &["pull"]));
    assert_repos_equal!(&developer_repo, &client_repo);

    // verify b is as it was before
    assert_repos_equal!(&developer_repo, &bkup_b_repo);
    assert!(internal_repo_b.exists());

    //Again, repo a is nonexistent (since the mirror cannot succeed) and b stays as the internal active copy.
    assert!(!internal_repo_a.exists());
    //assert_repos_not_equal!(&internal_repo_a, &internal_repo_b);
    assert_repos_equal!(&bkup_a_repo, &developer_repo);
    assert_repos_equal!(&bkup_a_repo, &bkup_b_repo);

    //and just make sure our two backup-up git-a repos are equal: becuase we ascertain the first is identical to pre-mirror failure a and b.
    assert_repos_equal!(&developer_repo, &bkup_b_repo);
}
