use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU16, Ordering},
};
use tempfile::TempDir;
use workerlib::LorrySpec;

pub fn prep_temp_folder(name: &str) -> TempDir {
    tempfile::Builder::new()
        .prefix(&format!("test-{name}-"))
        .tempdir_in(test_base_dir())
        .expect("Unable to create temporary directory for test")
}

pub fn test_base_dir() -> PathBuf {
    let mut base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    base.push("tests");
    base.push("networked");
    std::fs::create_dir_all(&base).expect("Unable to create test base directory");
    base
}

pub fn run_cmd<P: AsRef<Path>>(local: P, cmd: &str, args: &[&str]) -> bool {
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

pub fn get_all_relative_paths<P: AsRef<Path>>(p: P, top_level: bool) -> Vec<String> {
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

    let f: _ = dirs.flat_map(|d| get_all_relative_paths(d, false));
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

pub fn repos_equal(left: &Path, right: &Path) -> Result<(), String> {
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

pub fn create_config(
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
        serde_yaml::to_string::<Vec<distributed::read_config::Config>>(lorry_configs).unwrap()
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

pub async fn wait_for_mirror(
    controller_addr: &url::Url,
    mut client_handle: &mut tokio::task::JoinHandle<()>,
    mut server_handle: &mut tokio::task::JoinHandle<()>,
    job_path: &'static str,
) -> distributed::list_lorries::LorryResult {
    let mut url = controller_addr
        .join(distributed::list_lorries::PATH)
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
        let lorries = response
            .json::<Vec<distributed::list_lorries::LorryResult>>()
            .await
            .unwrap();
        tracing::debug!("lorries returned: {:?}", lorries);
        let my_lorry = lorries
            .into_iter()
            .filter(|r| r.path == distributed::comms::LorryPath::new(job_path.to_string()))
            .collect::<Vec<_>>();
        assert_eq!(my_lorry.len(), 1);

        my_lorry.into_iter().next().unwrap()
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

pub async fn update_controller_config(controller_addr: &url::Url) {
    {
        tracing::info!("telling server to update conf");
        let client = reqwest::Client::new();
        let mut url = controller_addr
            .join(distributed::read_config::PATH)
            .expect("Could not create the full request URL");
        url.set_port(Some(controller_addr.port().unwrap())).unwrap();

        let request = client.get(url).header("content-type", "application/json");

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

pub async fn set_up_minion(
    temp_dir: &TempDir,
    downstream: &Path,
    controller_addr: &url::Url,
) -> (tokio::task::JoinHandle<()>, PathBuf, PathBuf) {
    let minion_config_dir = temp_dir.path().join("minion_config");

    let minion_working_area = temp_dir.path().join("minion_working_dir");

    let client_handle = tokio::spawn({
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(logging::LogLevel, String)>();
        let controller_addr = controller_addr.clone();
        let workd = minion_working_area.clone();
        let downstream = downstream.to_path_buf();
        async move {
            let client_args = distributed::minion::MinionArguments {
                controller_address: controller_addr,
                controller_timeout: std::time::Duration::from_secs(10),
                sleep: std::time::Duration::from_secs(5),
                mirroring_settings: workerlib::Arguments {
                    working_area: workd.clone(),
                    mirror_server_base_url: downstream.clone().to_str().unwrap().to_string(),
                    pull_only: false,
                    verbose_logging: false,
                    repack: false,
                    keep_multiple_backups: false,
                    push_options: vec![],
                    check_ssl_certificates: false,
                    transmitter: tx,
                },
            };

            distributed::minion::work(client_args, &mut rx).await;
        }
    });

    (client_handle, minion_config_dir, minion_working_area)
}

pub fn create_lorry_files(
    temp_dir: &TempDir,
    lorry_files: &Vec<(String, std::collections::BTreeMap<&str, LorrySpec>)>,
) -> PathBuf {
    let dot_lorry_files_container = temp_dir.path().join("lorry_file_container");

    std::fs::create_dir(&dot_lorry_files_container).unwrap();

    for (file_name, contents) in lorry_files {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .open(&dot_lorry_files_container.join(file_name))
            .unwrap();

        write!(f, "{}", serde_yaml::to_string(&contents).unwrap()).unwrap();
    }
    dot_lorry_files_container
}

pub fn get_controller_base_address() -> reqwest::Url {
    static PORT: AtomicU16 = AtomicU16::new(8080);
    let this_port = PORT.fetch_add(1, Ordering::AcqRel);

    format!("http://127.0.0.1:{this_port}").parse().unwrap()
}
