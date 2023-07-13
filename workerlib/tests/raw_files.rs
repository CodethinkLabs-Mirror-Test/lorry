use std::fs;

use workerlib::{extract_lorry_specs, mirror, Arguments, MirroringError, PushToMirrorError};

#[macro_use]
mod common;

use common::{prep_temp_folder, run_cmd, write_to_file};

#[tokio::test]
async fn raw_files() {
    let lorry_dir = prep_temp_folder("lorry_internal");
    let mirror_dir = prep_temp_folder("mirror");
    let client_dir = prep_temp_folder("client");
    // if I don't create a repo here, then it fails. Is this the intended behaviour? is it expected that a git repo be created at the destination before creating a lorry pointing to it?
    //yes, yes it is. lorry-controller handles this (I think, not 100%. Seems ot happen in lorrycontroller/local.py|gitlab.py|...)
    let repo_name = "test";
    run_cmd(
        &mirror_dir,
        "git",
        &[
            "init",
            "--bare",
            "-b",
            workerlib::DEFAULT_BRANCH_NAME,
            repo_name,
        ],
    );

    let upstream_dir = prep_temp_folder("upstream");

    write_to_file(
        &upstream_dir.path().join("file"),
        "First raw file version".as_bytes(),
    )
    .unwrap();

    write_to_file(
        &upstream_dir.path().join("anotherfile"),
        "GFDFGAFH".as_bytes(),
    )
    .unwrap();

    write_to_file(&upstream_dir.path().join("atroot"), "VFASFSFSDF".as_bytes()).unwrap();

    let lorry = &extract_lorry_specs(format!(
        "test:
    type: raw-file
    urls:
    - destination: {}
      url: file://{}
    - destination: {}
      url: file://{}
    - destination: .
      url: file://{}
    ",
        "testingtesting123/aaa",
        upstream_dir.path().join("file").to_str().unwrap(),
        "aaa/thingmajic/andalongerpath",
        upstream_dir.path().join("anotherfile").to_str().unwrap(),
        upstream_dir.path().join("atroot").to_str().unwrap(),
    ))
    .unwrap()[repo_name];

    eprintln!("{:?}", lorry);

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
    let _logger_handle = tokio::task::spawn(async move {
        while let Some((_, _)) = rx.recv().await {} //drain the channel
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

    //expect everything to be fine up until failing to push
    //that isn't *correct*, but it it "OK" since it is a limitation of the test enviroment.
    //git LFS does not like pushing to a local URL.
    //The push instuction should pass in the real enviroment, and given that pushing is the last operation in the sequence, then that means the mirror operation ran fine.
    //See: https://github.com/git-lfs/git-lfs/issues/2164

    let res = mirror(repo_name, lorry, &args).await;
    if let Err(MirroringError::DownstreamPushFailed(PushToMirrorError::CouldNotPush { source })) =
        res
    {
        eprintln!("'success': {:?}", source);
    } else {
        eprintln!("{:?}", res);
        // retain the lorry dir for debugging
        drop(lorry_dir.into_path());
        unreachable!();
    }

    //test the internal repos. They should be OK,even if the downstream isn't

    run_cmd(
        client_dir.path(),
        "git",
        &[
            "clone",
            lorry_dir
                .path()
                .join(repo_name)
                .join("git-a")
                .to_str()
                .unwrap(),
        ],
    );

    let client_git_dir = client_dir.path().join("git-a");
    run_cmd(&client_git_dir, "git", &["lfs", "install"]);

    run_cmd(&client_git_dir, "git", &["fetch"]);
    run_cmd(&client_git_dir, "git", &["lfs", "pull"]);

    assert_eq!(
        fs::read(
            client_git_dir
                .join("testingtesting123")
                .join("aaa")
                .join("file")
        )
        .unwrap(),
        fs::read(upstream_dir.path().join("file")).unwrap()
    );

    assert_eq!(
        fs::read(
            client_git_dir
                .join("aaa")
                .join("thingmajic")
                .join("andalongerpath")
                .join("anotherfile")
        )
        .unwrap(),
        fs::read(upstream_dir.path().join("anotherfile")).unwrap()
    );

    assert_eq!(
        fs::read(client_git_dir.join("atroot")).unwrap(),
        fs::read(upstream_dir.path().join("atroot")).unwrap()
    );

    write_to_file(
        &upstream_dir.path().join("file3"),
        "Third raw file.".as_bytes(),
    )
    .unwrap();

    let lorry = &extract_lorry_specs(format!(
        "test:
    type: raw-file
    urls:
    - destination: {}
      url: file://{}
    - destination: {}
      url: file://{}
    - destination: {}
      url: file://{}
    - destination: .
      url: file://{}
    ",
        "testingtesting123/aaa",
        upstream_dir.path().join("file").to_str().unwrap(),
        "aaa/thingmajic/andalongerpath",
        upstream_dir.path().join("anotherfile").to_str().unwrap(),
        "f3",
        upstream_dir.path().join("file3").to_str().unwrap(),
        upstream_dir.path().join("atroot").to_str().unwrap(),
    ))
    .unwrap()[repo_name];

    //mirror twice becuase otherwisethe updates will only be in git-b...
    let res = mirror(repo_name, lorry, &args).await;
    if let Err(MirroringError::DownstreamPushFailed(PushToMirrorError::CouldNotPush { source })) =
        res
    {
        eprintln!("'success': {:?}", source);
    } else {
        eprintln!("{:?}", res);
        panic!();
    }

    let res = mirror(repo_name, lorry, &args).await;
    if let Err(MirroringError::DownstreamPushFailed(PushToMirrorError::CouldNotPush { source })) =
        res
    {
        eprintln!("'success': {:?}", source);
    } else {
        eprintln!("{:?}", res);
        panic!();
    }

    run_cmd(&client_git_dir, "git", &["pull"]);

    assert_eq!(
        fs::read(
            client_git_dir
                .join("testingtesting123")
                .join("aaa")
                .join("file")
        )
        .unwrap(),
        fs::read(upstream_dir.path().join("file")).unwrap()
    );

    assert_eq!(
        fs::read(
            client_git_dir
                .join("aaa")
                .join("thingmajic")
                .join("andalongerpath")
                .join("anotherfile")
        )
        .unwrap(),
        fs::read(upstream_dir.path().join("anotherfile")).unwrap()
    );
    assert_eq!(
        fs::read(client_git_dir.join("f3").join("file3")).unwrap(),
        fs::read(upstream_dir.path().join("file3")).unwrap()
    );

    assert_eq!(
        fs::read(client_git_dir.join("atroot")).unwrap(),
        fs::read(upstream_dir.path().join("atroot")).unwrap()
    );

    let lorry = &extract_lorry_specs(format!(
        "test:
    type: raw-file
    urls:
    - destination: {}
      url: file://{}
    - destination: {}
      url: file://{}
    ",
        "testingtesting123/aaa",
        upstream_dir.path().join("file").to_str().unwrap(),
        "f3",
        upstream_dir.path().join("file3").to_str().unwrap(),
    ))
    .unwrap()[repo_name];
    //mirror twice becuase otherwisethe updates will only be in git-b...
    let res = mirror(repo_name, lorry, &args).await;
    if let Err(MirroringError::DownstreamPushFailed(PushToMirrorError::CouldNotPush { source })) =
        res
    {
        eprintln!("'success': {:?}", source);
    } else {
        eprintln!("{:?}", res);
        panic!();
    }

    let res = mirror(repo_name, lorry, &args).await;
    if let Err(MirroringError::DownstreamPushFailed(PushToMirrorError::CouldNotPush { source })) =
        res
    {
        eprintln!("'success': {:?}", source);
    } else {
        panic!("{:?}", res);
    }

    run_cmd(&client_git_dir, "git", &["pull"]);

    assert_eq!(
        fs::read(
            client_git_dir
                .join("testingtesting123")
                .join("aaa")
                .join("file")
        )
        .unwrap(),
        fs::read(upstream_dir.path().join("file")).unwrap()
    );

    assert!(!client_git_dir
        .join("aaa")
        .join("thingmajic")
        .join("andalongerpath")
        .join("anotherfile")
        .exists());

    assert_eq!(
        fs::read(client_git_dir.join("f3").join("file3")).unwrap(),
        fs::read(upstream_dir.path().join("file3")).unwrap()
    );

    //TODO test last-modified header bit
}
