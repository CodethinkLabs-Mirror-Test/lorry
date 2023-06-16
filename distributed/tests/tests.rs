//TODO do note that these tests do not like being parallelised due to using the same IP addresses. Try to solve this, (i.e generate unique ports for the controller) but until then, justr un tests with `cargo test -- --test-threads=1`

use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU16, Ordering},
};

use tempfile::{Builder, TempDir};

use distributed::ControllerSettings;
use workerlib::LorrySpec;

fn prep_temp_folder(name: &str) -> TempDir {
    Builder::new()
        .prefix(&format!("test-{name}-"))
        .tempdir_in(test_base_dir())
        .expect("Unable to create temporary directory for test")
}

fn test_base_dir() -> PathBuf {
    let mut base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    base.push("tests");
    base.push("networked");
    std::fs::create_dir_all(&base).expect("Unable to create test base directory");
    base
}

fn run_cmd<P: AsRef<Path>>(local: P, cmd: &str, args: &[&str]) -> bool {
    let mut child_process = Command::new(cmd);

    child_process
        .args(args)
        .env("GIT_CEILING_DIRECTORIES", local.as_ref().parent().unwrap());

    tracing::debug!("Running: {cmd} {:?}", args);
    let child_output = child_process
        .current_dir(local)
        .stdin(Stdio::null())
        .output()
        .expect("Unable to run subcommand");
    //if !child_output.status.success() {
    tracing::debug!("Status was: {:?}", child_output.status.code());
    tracing::debug!("Stdout was:\n{:?}", String::from_utf8(child_output.stdout));
    tracing::debug!("Stderr was:\n{:?}", String::from_utf8(child_output.stderr));
    //}
    child_output.status.success()
}

fn get_all_relative_paths<P: AsRef<Path>>(p: P, top_level: bool) -> Vec<String> {
    let p = p.as_ref();
    let folder_name = p.file_name().unwrap().to_os_string().into_string().unwrap();

    let files = p
        .read_dir()
        .unwrap()
        .map(|r| r.unwrap().path())
        .filter(|f| f.is_file())
        .map(|n| n.file_name().unwrap().to_os_string().into_string().unwrap());
    //.collect::<Vec<_>>();

    let dirs = p
        .read_dir()
        .unwrap()
        .map(|r| r.unwrap().path())
        .filter(|f| f.is_dir());

    let f = dirs.map(|d| get_all_relative_paths(&d, false)).flatten();
    //.collect::<Vec<_>>();

    if !top_level {
        f.chain(files)
            .map(|s| {
                //append the folder name to the filenames given

                format!("{}/{}", folder_name, s)
            })
            .collect()
    } else {
        f.chain(files).collect()
    }
}

fn repos_equal(left: &Path, right: &Path) -> Result<(), String> {
    let temp_dir: TempDir = prep_temp_folder("comparisions");
    let clone_repo = |repo: &Path| {
        let cloned = temp_dir
            .path()
            .join(repo.file_name().unwrap().to_str().unwrap());
        std::fs::create_dir_all(&cloned).unwrap();
        run_cmd(&cloned, "git", &["clone", repo.to_str().unwrap(), "."]);
        cloned
    };

    let left = clone_repo(left);
    let right = clone_repo(right);

    //std::thread::sleep(std::time::Duration::from_secs(300));

    let get_file_list = |repo: &Path| {
        let file_list = get_all_relative_paths(repo, true);
        //filter out the .git folder, since we want to compare the final, output files
        let is_git_directory = |name: &str| -> bool { name.starts_with(".git/") };
        let mut file_list = file_list
            .into_iter()
            .filter(|s| !is_git_directory(s))
            .collect::<Vec<_>>();

        file_list.sort();
        file_list
    };

    let left_file_list = get_file_list(&left);
    let right_file_list = get_file_list(&right);

    if left_file_list != right_file_list {
        return Err(format!(
            "File lists not equal: {:?} vs {:?}",
            left_file_list, right_file_list
        ));
    }

    let file_pairs = left_file_list.iter().zip(right_file_list.iter());

    file_pairs
        .map(|(u, d)| (left.join(u), right.join(d)))
        .filter_map(|(upstream_file, downstream_file)| {
            if std::fs::read(&upstream_file).expect(&format!(
                "couldnt read {}",
                &upstream_file.to_string_lossy()
            )) != std::fs::read(&downstream_file).expect(&format!(
                "couldnt read {}",
                &downstream_file.to_string_lossy()
            )) {
                Some(Err::<(), String>(format!(
                    "Files {:?} and {:?} not equal: {:?} vs {:?}",
                    left_file_list,
                    right_file_list,
                    std::fs::read(&upstream_file).expect(&format!(
                        "couldnt read {}",
                        &upstream_file.to_string_lossy()
                    )),
                    std::fs::read(&downstream_file).expect(&format!(
                        "couldnt read {}",
                        &downstream_file.to_string_lossy()
                    ))
                )))
            } else {
                None
            }
        })
        .next()
        .unwrap_or(Ok(()))
}

fn create_config(
    temp_dir: &TempDir,
    lorry_configs: &Vec<distributed::read_config::Config>,
) -> PathBuf {
    let confgit_dir = temp_dir.path().join("CONFGIT");

    std::fs::create_dir(&confgit_dir).unwrap();
    run_cmd(
        &confgit_dir,
        "git",
        &["init", "-b", workerlib::DEFAULT_BRANCH_NAME],
    );
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(confgit_dir.join("lorry-controller.conf"))
        .unwrap();

    //TODO a test with multiple configs?
    write!(
        f,
        "{}",
        serde_json::to_string::<Vec<distributed::read_config::Config>>(lorry_configs).unwrap()
    )
    .unwrap();
    run_cmd(&confgit_dir, "git", &["add", "*"]);
    run_cmd(
        &confgit_dir,
        "git",
        &["commit", "-a", "-m", "Commited config."],
    );

    confgit_dir
}

async fn wait_for_mirror(
    controller_addr: &url::Url,
    mut client_handle: &mut tokio::task::JoinHandle<()>,
    mut server_handle: &mut tokio::task::JoinHandle<()>,
    job_path: &'static str,
) -> distributed::list_lorries::LorryResult {
    let mut url = controller_addr
        .join("/1.0/list-lorries")
        .expect("Could not create the full request URL");
    url.set_port(Some(controller_addr.port().unwrap())).unwrap(); //TODO is this line necessary
    let url = url;

    let send_request = move |url: url::Url| async move {
        let client = reqwest::Client::new();
        let request = client.get(url).header("content-type", "application/json");

        //get the response
        let response = request.send().await.unwrap();
        let r = response.status().is_success();
        assert!(r);
        let jsons = response.text().await.unwrap();
        let lorries =
            serde_json::from_str::<Vec<distributed::list_lorries::LorryResult>>(jsons.as_str())
                .unwrap();
        tracing::debug!("lorries returned: {:?}", lorries);
        let my_lorry = lorries
            .into_iter()
            .filter(|r| r.path == job_path)
            .collect::<Vec<_>>();
        assert_eq!(my_lorry.len(), 1);
        let my_lorry = my_lorry.into_iter().nth(0).unwrap();
        my_lorry
    };

    let tester_handle = tokio::spawn({
        let initial_timestamp = {
            let my_lorry = send_request(url.clone()).await;
            my_lorry.last_run
        };

        async move {
            loop {
                let my_lorry = send_request(url.clone()).await;
                if my_lorry.last_run_results.is_finished() && my_lorry.last_run > initial_timestamp
                {
                    return my_lorry;
                }
            }
        }
    });

    match tokio::time::timeout(std::time::Duration::from_secs(60 * 1), async move {
        tokio::select!(
            Ok(l) = tester_handle => {l}
            _ = &mut client_handle => panic!("Client shouldn't exit"),
            _ = &mut server_handle => panic!("Server shouldn't exit!"),
        )
    })
    .await
    {
        Ok(l) => {
            tracing::info!("Seems to have passed...");
            l
        }
        Err(_) => panic!("Took too long, assuming the test failed..."),
    }
}

async fn update_controller_config(controller_addr: &url::Url) {
    {
        tracing::info!("telling server to update conf");
        let client = reqwest::Client::new();
        let mut url = controller_addr
            .join("/1.0/read-configuration")
            .expect("Could not create the full request URL");
        url.set_port(Some(controller_addr.port().unwrap())).unwrap();

        let request = client
            .get(url)
            //.header("Content-type", "application/x-www-form-urlencoded") //TODO this is not specifying JSON. The python version does not send JSON, but we are.
            .header("content-type", "application/json")
            // /.body(serde_json::to_string(&params_to_send).unwrap())
            //.timeout(args.controller_timeout);
            ;

        //get the response
        let response = request.send().await.unwrap();
        let r = response.status().is_success();

        tracing::debug!(
            "Response from updating config...{:?}",
            &response.text().await
        );

        assert!(r);
    }
}

fn create_minion_config(minion_config_dir: &Path, downstream: &Path) -> PathBuf {
    let minion_conf_path = minion_config_dir.join("minion.conf");
    std::fs::create_dir(minion_config_dir).unwrap();
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(&minion_conf_path)
        .expect("Failed to open file for writing");

    let minion_config_contents = format!(
        "[config]
mirror-base-url-push = {0}
mirror-base-url-fetch = {0}
#working-area = /data/working-area
bundle = never
tarball = never
verbose = no
log = stderr
log-level = debug
test-parsing-only = false",
        downstream.to_str().unwrap().to_string()
    ); //TODO mirror-base-url-fetch is kinda badly named; it's the *downstrea* iirc but used only for LFS.

    write!(f, "{}", minion_config_contents).expect("failed to write config");

    minion_conf_path
}

async fn set_up_minion(
    temp_dir: &TempDir,
    downstream: &Path,
    controller_addr: &url::Url,
) -> (tokio::task::JoinHandle<()>, PathBuf, PathBuf) {
    let minion_config_dir = temp_dir.path().join("minion_config");
    let minion_conf_path = create_minion_config(&minion_config_dir, &downstream);

    let minion_working_area = temp_dir.path().join("minion_working_dir");

    let client_handle = tokio::spawn({
        let controller_addr = controller_addr.clone();
        let t = minion_working_area.clone();
        async move {
            let client_args = distributed::minion::MinionArguments {
                controller_address: controller_addr,
                controller_timeout: std::time::Duration::from_secs(10),
                sleep: std::time::Duration::from_secs(5),
                lorry_config_files: vec![minion_conf_path], //TODO would prefer to pass a config object directly...
                lorry_working_area: t,
                proxy_config: None, //This isn't actually used inside `work` anyway, it's should be broken out of this struct
                downstream_server: None,
            };

            distributed::minion::work(&client_args).await;
        }
    });

    (client_handle, minion_config_dir, minion_working_area)
}

fn create_lorry_files(
    temp_dir: &TempDir,
    lorry_files: &Vec<(String, BTreeMap<&str, LorrySpec>)>,
) -> PathBuf {
    let dot_lorry_files_container = temp_dir.path().join("lorry_file_container");

    std::fs::create_dir(&dot_lorry_files_container).unwrap();

    for (file_name, contents) in lorry_files {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .open(&dot_lorry_files_container.join(file_name))
            .unwrap();

        write!(f, "{}", serde_json::to_string(&contents).unwrap()).unwrap();
    }
    dot_lorry_files_container
}

fn set_up_tracing_subscriber() {
    tracing_subscriber::fmt()
        /* .with_span_events(
            tracing_subscriber::fmt::format::FmtSpan::NEW
                | tracing_subscriber::fmt::format::FmtSpan::CLOSE,
        )*/
        .with_file(true)
        .with_line_number(true)
        .with_max_level(tracing::Level::DEBUG)
        .without_time()
        .compact()
        .try_init()
        .ok();
}

fn get_controller_base_address() -> reqwest::Url {
    static PORT: AtomicU16 = AtomicU16::new(8080);
    let this_port = PORT.fetch_add(1, Ordering::AcqRel);

    format!("http://127.0.0.1:{this_port}").parse().unwrap()
}

#[tokio::test]
async fn one_mirror_one_job() {
    const TEST_LORRY_NAME: &str = "mrorr";
    const TEST_LORRY_PREFIX: &str = "upstream";
    const TEST_LORRY_PATH: &str = "upstream/mrorr";
    set_up_tracing_subscriber();

    let controller_addr = get_controller_base_address();
    let temp_dir: TempDir = prep_temp_folder("1m1j");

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
                interval: distributed::comms::Interval::new(30), //Do a mirror every minute
                prefix: TEST_LORRY_PREFIX.to_string(),
                globs: vec![dot_lorry_files_container
                    .join("*.lorry")
                    .to_str()
                    .unwrap()
                    .to_string()],
                timeout: distributed::comms::Interval::new(60), //TODO this field isn't actually used rn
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
        debug_real_confgit: true,
        configuration_directory: controller_config_dir,
        confgit_url: confgit_dir.to_str().unwrap().to_string(),
        confgit_branch: workerlib::DEFAULT_BRANCH_NAME.to_string(),
    };

    let app = distributed::app(&db_url, app_settings)
        .await
        .into_make_service();

    let server = axum::Server::bind(&controller_addr.socket_addrs(|| None).unwrap()[0]).serve(app);
    //TODO I hope communication over localhost works...
    let mut server_handle = tokio::spawn(async move {
        server.await.expect("Failed to run server..");
    });
    // ping the read_config endpoint so update CONFGIT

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
    repos_equal(
        &downstream.join(format!("{}", TEST_LORRY_PATH)),
        &upstream,
    )
    .expect("Upstream not equal to downstream!");
    tracing::info!("Done!");
}

#[tokio::test]
async fn purge() {
    const TEST_LORRY_NAME: &str = "mrorr";
    const TEST_LORRY_PREFIX: &str = "prefix";
    const TEST_LORRY_PATH: &str = "prefix/mrorr";

    set_up_tracing_subscriber();
    let controller_addr = get_controller_base_address();
    let temp_dir: TempDir = prep_temp_folder("purge");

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
                timeout: distributed::comms::Interval::new(60), //TODO this field isn't actually used rn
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

        debug_real_confgit: true,
        configuration_directory: controller_config_dir,
        confgit_url: confgit_dir.to_str().unwrap().to_string(),
        confgit_branch: workerlib::DEFAULT_BRANCH_NAME.to_string(),
    };

    let app = distributed::app(&db_url, app_settings)
        .await
        .into_make_service();

    let server = axum::Server::bind(&controller_addr.socket_addrs(|| None).unwrap()[0]).serve(app);
    //TODO I hope communication over localhost works...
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
        repos_equal(
            &downstream.join(format!("{}", TEST_LORRY_PATH)),
            &upstream,
        )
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
            .write("CORRUPTED FILE".as_bytes())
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
        repos_equal(
            &downstream.join(format!("{}", TEST_LORRY_PATH)),
            &upstream,
        )
        .expect("Downstream does not mirror upstream; lorry is failing to do it's basic function!");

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
            &downstream.join(format!("{}", TEST_LORRY_PATH)),
            &minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-a"),
        )
        .expect_err("Downstream got corrupted!");

        repos_equal(
            &downstream.join(format!("{}", TEST_LORRY_PATH)),
            &minion_working_area
                .join(TEST_LORRY_PATH.replace('/', "_"))
                .join("git-b"),
        )
        .expect_err("Downstream got corrupted!");
    }

    //notify the deletion access point that we would like to  get rid of this repo so we can repopulate it
    let mut url = controller_addr
        .join("/1.0/purge")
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

    repos_equal(
        &downstream.join(format!("{}", TEST_LORRY_PATH)),
        &upstream,
    )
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
        .exists())

    //hurray the purge was carried out successfully, and we recovered from corrupted internals sucessfully
}

//TODO tests to make:
// Test multiple .lorry files being pointed to in a single Config object
// Test multiple Config objects in one vec
// Test the disk usage logging - I noticed some bugs with it, not 100% that my path fixes also fixed *it*
