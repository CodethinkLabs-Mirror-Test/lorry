use std::io::Write;

mod common;
use distributed::ControllerSettings;

use crate::common::{
    create_config, create_lorry_files, get_controller_base_address, prep_temp_folder, run_cmd,
    update_controller_config,
};

#[tokio::test]
async fn remove_ghost_jobs() {
    const TEST_LORRY_NAME: &str = "mrorr";
    const TEST_LORRY_PREFIX: &str = "upstream";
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
            b.insert(TEST_LORRY_PATH, lorry_contents);
            b
        })],
    );

    const MIRRORING_INTERVAL: i64 = 5;

    //Set up the CONFGIT repo
    let confgit_dir = create_config(
        &temp_dir,
        &vec![distributed::read_config::Config::Lorries(
            distributed::read_config::LorryConfig {
                interval: distributed::comms::Interval::new(MIRRORING_INTERVAL),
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

    //set up the "remote" downstream - this is isrrelevant but required for config. If the minion were real, it would mirror to here
    let downstream = temp_dir.path().join("downstream");
    std::fs::create_dir_all(&downstream).unwrap();

    //Set up the server
    let controller_config_dir = controller_dir.join("config");
    let app_settings = ControllerSettings {
        configuration_directory: controller_config_dir,
        confgit_url: confgit_dir.to_str().unwrap().to_string(),
        confgit_branch: workerlib::DEFAULT_BRANCH_NAME.to_string(),
        downstream: distributed::downstream::Downstream::Local(
            distributed::hosts::local::LocalDownstream {
                base_dir: downstream,
            },
        ),
    };

    let controller = distributed::app(&db_url, app_settings).await;
    let app = controller.router.into_make_service();

    let server = axum::Server::bind(&controller_addr.socket_addrs(|| None).unwrap()[0]).serve(app);
    let mut server_handle = tokio::spawn(async move {
        server.await.expect("Failed to run server..");
    });
    // ping the read_config endpoint so update CONFGIT

    update_controller_config(&controller_addr).await;

    //give the server time to update its config

    match tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::select!(
            _ = &mut server_handle => panic!("Server shouldn't exit!"),
        )
    })
    .await
    {
        Ok(_) => panic!("This shouldn't happen"),
        Err(_) => tracing::debug!("The server should have updated by now"),
    }

    //now we pretend to be a minion, and ask the controller for a job. We have no intention of working on it though...
    let mut get_job_url = controller_addr
        .join(<distributed::comms::JobRequest as distributed::comms::Communication>::PATH)
        .expect("Could not create the full request URL");
    get_job_url
        .set_port(Some(controller_addr.port().unwrap()))
        .unwrap(); //TODO is this line necessary
    let get_job_url = get_job_url;

    let client = reqwest::Client::new();
    let request = client
        .post(get_job_url.clone())
        .header("content-type", "application/json")
        .json(&distributed::comms::JobRequest {
            host: gethostname::gethostname()
                .to_str()
                .expect("My HostName is not a valid string.")
                .to_string(),
            pid: std::process::id(),
        });

    let response = request.send().await.unwrap();
    assert!(response.status().is_success());
    let assigned_job = response
        .json::<Option<distributed::comms::Job>>()
        .await
        .expect("This request should not fail!")
        .expect("Should get a job!");

    // wait some time, let the server run, for say,3 MIRRORING_INTERVALs. If we miss 3 mirroring cycles we certainly should be considered a ghost job!
    match tokio::time::timeout(
        std::time::Duration::from_secs(MIRRORING_INTERVAL as u64 * 3),
        async {
            tokio::select!(
                _ = &mut server_handle => panic!("Server shouldn't exit!"),
            )
        },
    )
    .await
    {
        Ok(_) => panic!("This shouldn't happen"),
        Err(_) => tracing::debug!("Time has passed..."),
    }
    //call get-jobs again, to verify that the controller will not serve the job up
    let request = client
        .post(get_job_url.clone())
        .header("content-type", "application/json")
        .json(&distributed::comms::JobRequest {
            host: gethostname::gethostname()
                .to_str()
                .expect("My HostName is not a valid string.")
                .to_string(),
            pid: std::process::id(),
        });

    let response = request.send().await.unwrap();

    assert!(!server_handle.is_finished());

    assert!(response
        .json::<Option<distributed::comms::Job>>()
        .await
        .expect("should not fail to parse!")
        .is_none());

    //call list_jobs to check that the job is considered running (it isn't being run since it isn't a real minion...)

    let list_jobs_url = controller_addr.join(distributed::list_jobs::PATH).unwrap();
    let request = client
        .get(list_jobs_url)
        .header("content-type", "application/json");

    let response = request.send().await.unwrap();

    //We treat the error type as a string, becuase we don't want to parse it anyway, and it would require implementing Deserialize on it.
    let body = response
        .json::<Vec<distributed::list_jobs::JobResult>>()
        .await
        .expect("should not fail to parse!");

    assert!(body.len() == 1);

    assert!(body
        .iter()
        .any(|j| j.id == assigned_job.id
            && j.exit_status == distributed::comms::JobExitStatus::Running));

    //Call the remove-ghost-jobs endpoint and check we didn't recieve any errors
    let request = client
        .get(
            controller_addr
                .join(distributed::remove_ghost_jobs::PATH)
                .unwrap(),
        )
        .header("content-type", "application/json");

    let response = request.send().await.unwrap();

    let body = response
        .json::<distributed::remove_ghost_jobs::GhostBustingResults>()
        .await
        .unwrap();

    assert_eq!(body.failed_to_check.len(), 0);
    assert_eq!(body.failed_to_stop.len(), 0);
    assert_eq!(body.stopped_ghosts.len(), 1);
    assert!(body.stopped_ghosts.iter().all(|j| j.id == assigned_job.id));

    // call list-jobs again to verify the job is no lionger considered running
    let list_jobs_url = controller_addr.join(distributed::list_jobs::PATH).unwrap();
    let request = client
        .get(list_jobs_url)
        .header("content-type", "application/json");

    let response = request.send().await.unwrap();

    //We treat the error type as a string, becuase we don't want to parse it anyway, and it would require implementing Deserialize on it.
    let body = response
        .json::<Vec<distributed::list_jobs::JobResult>>()
        .await
        .expect("should not fail to parse!");

    assert!(body.len() == 1);

    assert!(body
        .iter()
        .any(|j| j.id == assigned_job.id && j.exit_status.is_finished())); //TODO and exit code is 127?

    // call get-jobs one last time to verify the job is now made available

    //Wait for mirroring interval to pass...
    match tokio::time::timeout(
        std::time::Duration::from_secs(MIRRORING_INTERVAL as u64),
        async {
            tokio::select!(
                _ = &mut server_handle => panic!("Server shouldn't exit!"),
            )
        },
    )
    .await
    {
        Ok(_) => panic!("This shouldn't happen"),
        Err(_) => tracing::debug!("Time has passed..."),
    }

    let request = client
        .post(get_job_url.clone())
        .header("content-type", "application/json")
        .json(&distributed::comms::JobRequest {
            host: gethostname::gethostname()
                .to_str()
                .expect("My HostName is not a valid string.")
                .to_string(),
            pid: std::process::id(),
        });

    let response = request.send().await.unwrap();
    assert!(response.status().is_success());
    assert!(response
        .json::<Option<distributed::comms::Job>>()
        .await
        .expect("This request should not fail!")
        .is_some());
}
