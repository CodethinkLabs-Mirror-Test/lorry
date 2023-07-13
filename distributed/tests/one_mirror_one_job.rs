use std::io::Write;

mod common;
use distributed::ControllerSettings;

use crate::common::{
    create_config, create_lorry_files, get_controller_base_address, prep_temp_folder, repos_equal,
    run_cmd, set_up_minion, update_controller_config, wait_for_mirror,
};

#[tokio::test]
async fn one_mirror_one_job() {
    const TEST_LORRY_NAME: &str = "mrorr";
    const TEST_LORRY_PREFIX: &str = "upstream";
    const TEST_LORRY_PATH: &str = "upstream/mrorr";

    let controller_addr = get_controller_base_address();
    let temp_dir = prep_temp_folder("1m1j");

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
            .open(upstream.join("tracked_file"))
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
                interval: distributed::comms::Interval::new(30),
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
    let app = controller.router.into_make_service();

    let server = axum::Server::bind(&controller_addr.socket_addrs(|| None).unwrap()[0]).serve(app);
    let mut server_handle = tokio::spawn(async move {
        server.await.expect("Failed to run server..");
    });

    // ping the read_config endpoint to update CONFGIT
    update_controller_config(&controller_addr).await;

    let (mut client_handle, _minion_config_dir, _minion_working_area) =
        set_up_minion(&temp_dir, &downstream, &controller_addr).await;

    //Tests if the job has completed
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
    tracing::info!("Done!");
}
