mod common;

use common::{
    commit_changes, create_upstream, get_all_relative_paths, prep_temp_folder, run_cmd,
    write_to_file,
};
use tempfile::TempDir;
use workerlib::{extract_lorry_specs, Arguments, mirror};

#[tokio::test]
async fn mirroring_creates_downstream() {
    //create a git repo to mirror from
    let upstream_dir = create_upstream(false);
    let first_commit_msg = "First commit";

    write_to_file(
        &upstream_dir.path().join("file"),
        first_commit_msg.as_bytes(),
    )
    .unwrap();

    commit_changes(&upstream_dir);

    let lorry_dir: TempDir = prep_temp_folder("lorry");

    let repo_name = "test";
    let lorry = &extract_lorry_specs(format!(
        "test:
    type: git
    url: {}",
        upstream_dir.path().to_str().unwrap()
    ))
    .unwrap()[repo_name];
    /*println!(
        "{:?}",
        mirror_dir.path().read_dir().unwrap().collect::<Vec<_>>()
    );*/

    let mirror_dir: TempDir = prep_temp_folder("mirror");
    let mirror_repo = mirror_dir.path().join("test");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
    let _logger_handle = tokio::task::spawn(async move {
        while let Some((_, msg)) = rx.recv().await {
            println!("{}", msg)
        } //drain the channel
    });
    let args: Arguments = Arguments {
        working_area: lorry_dir.path().to_path_buf(),
        mirror_server_base_url: mirror_dir.path().to_str().unwrap().to_string(),
        pull_only: false,
        verbose_logging: true,
        repack: false, //TODO test this flag at another point
        keep_multiple_backups: false,
        push_options: vec![],          //TODO test this flag at another point
        check_ssl_certificates: false, //TODO test this flag at another point
        transmitter: tx,
    };

    mirror(repo_name, lorry, &args).await.unwrap();
    let clientside_repo = prep_temp_folder("single_mirror_client");

    let clientside_dir = clientside_repo.path().join(repo_name);
    run_cmd(
        &clientside_repo,
        "git",
        &["clone", mirror_repo.to_str().unwrap(), repo_name],
    );
    assert_repos_equal!(upstream_dir.path(), &clientside_dir);

    //make a change to the "upstream" and verify it is copied across
    write_to_file(
        &upstream_dir.path().join("file"),
        "Second commit".as_bytes(),
    )
    .unwrap();

    commit_changes(upstream_dir.path());
    mirror(repo_name, lorry, &args).await.unwrap();
    run_cmd(&clientside_dir, "git", &["pull"]);

    //test that the repo is updated
    assert_repos_equal!(upstream_dir.path(), &clientside_dir);
}
