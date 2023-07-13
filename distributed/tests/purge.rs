use std::io::Write;

mod common;
use distributed::ControllerSettings;

use crate::common::{
    create_config, create_lorry_files, get_all_relative_paths, get_controller_base_address,
    prep_temp_folder, repos_equal, run_cmd, set_up_minion, update_controller_config,
    wait_for_mirror,
};

#[tokio::test]
async fn purge() {
    const TEST_LORRY_NAME: &str = "mrorr";
    const TEST_LORRY_PREFIX: &str = "prefix";
    const TEST_LORRY_PATH: &str = "prefix/mrorr";

    let controller_addr = get_controller_base_address();
    let temp_dir = prep_temp_folder("purge");

    //Set up the controller area
    let controller_dir = temp_dir.path().join("controller");
    std::fs::create_dir(&controller_dir).unwrap();
    let db_url = format!("sqlite:{}/lorries.db", controller_dir.to_str().unwrap());

    //set up the remote upstream
    let upstream = temp_dir.path().join("upstream");
    {
        std::fs::create_dir(&upstream).unwrap();
        run_cmd(
            &upstream,
            "git",
            &["init", "-b", workerlib::DEFAULT_BRANCH_NAME],
        );
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .open(&upstream.join("tracked_file"))
            .unwrap();

        write!(f, "tracked data is here and it should be mirrored").unwrap();

        run_cmd(&upstream, "git", &["add", "*"]);
        run_cmd(&upstream, "git", &["commit", "-a", "-m", "Commited file."]);
    }

    // Set up the lorry-pointer upstream
    let dot_lorry_files_container = create_lorry_files(
        &temp_dir,
        &vec![(format!("{}.lorry", TEST_LORRY_NAME), {
            let lorry_contents = workerlib::LorrySpec::Git(workerlib::lorry_specs::SingleLorry {
                url: upstream.to_str().unwrap().to_string(),
                check_ssl_certificates: false,
                refspecs: None,
            });

            let mut b = std::collections::BTreeMap::new();
            b.insert(TEST_LORRY_NAME, lorry_contents);
            b
        })],
    );

    //Set up the CONFGIT repo
    let confgit_dir = create_config(
        &temp_dir,
        &vec![distributed::read_config::Config::Lorries(
            distributed::read_config::LorryConfig {
                interval: distributed::comms::Interval::new(10),
                prefix: TEST_LORRY_PREFIX.to_string(),
                globs: vec![dot_lorry_files_container
                    .join("*.lorry")
                    .to_str()
                    .unwrap()
                    .to_string()],
                timeout: distributed::comms::Interval::new(60),
            },
        )],
    );

    //set up the "remote" downstream
    let downstream = temp_dir.path().join("downstream");
    std::fs::create_dir_all(&downstream).unwrap();

    let controller_config_dir = controller_dir.join("config");
    let app_settings = ControllerSettings {
        downstream: async_convert::TryInto::try_into(
            distributed::downstream::DownstreamSetup::Local {
                base_dir: downstream.clone(),
            },
        )
        .await
        .unwrap(),
        configuration_directory: controller_config_dir,
        confgit_url: confgit_dir.to_str().unwrap().to_string(),
        confgit_branch: workerlib::DEFAULT_BRANCH_NAME.to_string(),
    };

    let controller = distributed::app(&db_url, app_settings).await;
    let g = tracing::subscriber::set_default(controller.logger);
    let app = controller.router.into_make_service();

    let server = axum::Server::bind(&controller_addr.socket_addrs(|| None).unwrap()[0]).serve(app);

    let mut server_handle = tokio::spawn(async move {
        server.await.expect("Failed to run server..");
    });
    // ping the read_config endpoint so update CONFGIT

    update_controller_config(&controller_addr).await;

    let (mut client_handle, _minion_config_dir, minion_working_area) =
        set_up_minion(&temp_dir, &downstream, &controller_addr).await;

    //Tests if the job has completed; do this multiple times to allow the internal repos to populate
    for iter in 0..4 {
        tracing::info!("Makeing a good mirror");

        assert!(wait_for_mirror(
            &controller_addr,
            &mut client_handle,
            &mut server_handle,
            TEST_LORRY_PATH,
        )
        .await
        .last_run_results
        .is_success());
        //then, check that the mirror is in fact correct
        repos_equal(&downstream.join(TEST_LORRY_PATH), &upstream)
            .expect("Upstream not equal to downstream!");

        if iter >= 1 {
            //both internals should exist now; check that they have not been purged by the minion on suspicion of corruption
            //ok wow that's a comment that sounds like something else entirely
            assert!(minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-a")
                .exists());
            assert!(minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-b")
                .exists());
        }
    }
    tracing::info!("First mirrors succeeded!");

    //corrupt the internal repos

    let file_list = get_all_relative_paths(&minion_working_area, true);
    tracing::debug!("file list: {:?}", &file_list);
    let file_list = file_list
        .into_iter()
        .map(|s| minion_working_area.join(s))
        .filter(|f| f.is_file());
    file_list.for_each(|f| {
        tracing::debug!("Writing to {}", &f.display());

        let perms = f.as_path().metadata().unwrap().permissions();
        let readonly = perms.readonly();
        if readonly {
            tracing::debug!("File is readonly..");
            std::fs::set_permissions(f.as_path(), {
                let mut t = perms;
                t.set_readonly(false);
                t
            })
            .unwrap();
        }

        std::fs::OpenOptions::new()
            .write(true)
            .open(f)
            .unwrap()
            .write_all("CORRUPTED FILE".as_bytes())
            .unwrap();
    });

    //Pull a few times to corrupt the repos
    for _ in 0..4 {
        tracing::debug!("Making a corrupt mirror");
        let mirror_results = wait_for_mirror(
            &controller_addr,
            &mut client_handle,
            &mut server_handle,
            TEST_LORRY_PATH,
        )
        .await;
        tracing::debug!("output: {}", mirror_results.last_run_output.unwrap());
        assert!(!mirror_results.last_run_results.is_success());
        //then, check that the mirror is in fact correct
        repos_equal(&downstream.join(TEST_LORRY_PATH), &upstream).expect(
            "Downstream does not mirror upstream; lorry is failing to do it's basic function!",
        );

        repos_equal(
            &upstream,
            &minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-a"),
        )
        .expect_err("Working area was corrected?");

        repos_equal(
            &upstream,
            &minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-b"),
        )
        .expect_err("Working area was corrected?");

        repos_equal(
            &downstream.join(TEST_LORRY_PATH),
            &minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-a"),
        )
        .expect_err("Downstream got corrupted!");

        repos_equal(
            &downstream.join(TEST_LORRY_PATH),
            &minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-b"),
        )
        .expect_err("Downstream got corrupted!");
    }

    //notify the deletion access point that we would like to  get rid of this repo so we can repopulate it
    let mut url = controller_addr
        .join(distributed::purge_repo::PATH)
        .expect("Could not create the full request URL");
    url.set_port(Some(controller_addr.port().unwrap())).unwrap(); //TODO is this line necessary
    let url = url;

    let client = reqwest::Client::new();
    let request = client
        .post(url)
        .header("content-type", "application/json")
        .json(TEST_LORRY_PATH);

    //get the response
    let response = request.send().await.unwrap();
    let r = response.status().is_success();
    assert!(r);
    //purge should be successfully initiated

    //The purge should be carried out during this mirror, cleaning up the mirroing process and allowing the process to run again
    let mirror_results = wait_for_mirror(
        &controller_addr,
        &mut client_handle,
        &mut server_handle,
        TEST_LORRY_PATH,
    )
    .await;
    //tracing::debug!("mirror_results:{:?}", mirror_results);
    assert!(mirror_results.last_run_results.is_success());

    repos_equal(&downstream.join(TEST_LORRY_PATH), &upstream)
        .expect("Downstream does not mirror upstream; lorry is failing to do it's basic function!");

    repos_equal(
        &upstream,
        &minion_working_area
            .join(TEST_LORRY_PATH.replace('/', "_"))
            .join("git-a"),
    )
    .expect("Working area was not purged?");

    //Now we have ascertained git-a was rebuilt correctly, we are almost sure the purge was carried out. But first, check thatgit-b was deleted...
    assert!(!minion_working_area
        .join(TEST_LORRY_PATH.replace('/', "_"))
        .join("git-b")
        .exists());

    drop(g);
    //hurray the purge was carried out successfully, and we recovered from corrupted internals sucessfully
}
