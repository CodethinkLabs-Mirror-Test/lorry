use crate::comms::Job;

use super::comms;
use rand::Rng;
use std::{str::FromStr, time::Duration};
use tokio::{task::JoinHandle, time::sleep};
use tracing::{error, info};
use url::Url;

use utils::redact::redact;

/// Configuration for the minion program.
#[derive(Debug, Clone)]
pub struct WorkerArguments {
    /// General mirroring settings.
    pub mirroring_settings: workerlib::Arguments,

    /// Controller's address.
    pub controller_address: reqwest::Url,

    /// Username to use for auth when pushing to mirror
    pub username: Option<String>,

    /// Token for minion to use when pushing to mirror
    pub private_token: Option<String>,

    /// Downstream hostname
    pub host_name: Option<String>,

    /// Downstream port
    pub port: Option<u16>,

    /// Timeout for requests made to the controller.
    pub controller_timeout: Duration,

    /// How long to wait for if the controller did not give a job.
    pub sleep: Duration,
}

impl WorkerArguments {
    /// Initialise a config struct with default values, with an associated logging pipeline
    pub fn base() -> Self {
        let ms = workerlib::Arguments::base();
        Self {
            mirroring_settings: ms,
            controller_address: reqwest::Url::from_str("http://0.0.0.0:3000")
                .expect("This is a valid IP address"),
            controller_timeout: Duration::from_secs(10),
            sleep: Duration::from_secs(rand::thread_rng().gen_range(30..=60)),
            private_token: None,
            username: None,
            host_name: None,
            port: None,
        }
    }

    /// return a base url depending on job context
    pub fn base_url(&self, job: &Job) -> Url {
        let mut mirror_server_base_url = if let Some(ref token) = self.private_token {
            let mut url = job.mirror_server_base_url.clone();
            if job.insecure.expect("Internal error: It looks like you want to use a remote downstream but `insecure` hasn't been specified") {
            tracing::info!("Using http to push to mirror");
            url.set_scheme("http").unwrap_or_else(|_| panic!("Internal error: Failed to set scheme for {url}"));
        } else {
            tracing::info!("Using https to push to mirror");
        };
            url.set_username(&self.username.clone().expect("Internal error: private token provided without username - lorry should've caught this earlier!"))
            .expect("Internal error: Lorry failed to apply credentials for downstream server");
            url.set_password(Some(token))
                .expect("Internal error: Lorry failed to apply credentials for downstream server");
            url
        } else if job.mirror_server_base_url.scheme() == "file" {
            job.mirror_server_base_url.clone()
        } else {
            tracing::info!("Using ssh to push to mirror");
            Url::parse(&format!(
                "ssh://git@{}",
                job.mirror_server_base_url
                    .host_str()
                    .unwrap_or_else(|| panic!(
                        "Internal error: Lorry passed empty hostname to minion: {}",
                        job.mirror_server_base_url
                    ))
            ))
            .expect("Internal error: Failed to build ssh URL")
        };

        if let Some(host_name) = &self.host_name {
            mirror_server_base_url
                .set_host(Some(host_name))
                .expect("Logic error: Failed to set host name specified in worker conf");
        }

        if let Some(port) = self.port {
            mirror_server_base_url
                .set_port(Some(port))
                .expect("Logic error: Failed to set port number specified in worker conf");
        }

        mirror_server_base_url
    }
}

/// Run a worker.
pub async fn work(args: WorkerArguments) {
    let args = std::sync::Arc::new(args);

    info!("Waiting for new jobs...");

    loop {
        let new_job = get_new_job(args.as_ref()).await;
        match new_job {
            Some(j) => {
                let start = std::time::Instant::now();
                let lorry_name = j.lorry_name.clone();
                let lorry_type = match j.lorry_spec {
                    workerlib::LorrySpec::Git(_) => "Git".to_string(),
                    workerlib::LorrySpec::RawFiles(_) => "RawFiles".to_string(),
                    workerlib::LorrySpec::Tarball(_) => "Tarball".to_string(),
                };
                info!(
                    name = lorry_name,
                    lorry_type = lorry_type,
                    "Running new job {:?}",
                    j.lorry_spec
                );
                run_job(j, args.clone()).await;
                let end = start.elapsed();
                info!(
                    name = lorry_name,
                    lorry_type = lorry_type,
                    runtime = format!("{}ms", end.as_millis()),
                    "Job concluded"
                );
            }
            None => {
                info!(
                    "Got no job from the controller, sleeping for {}s",
                    args.sleep.as_secs()
                );
                // wait for new jobs
                sleep(args.sleep).await;
            }
        }
    }
}

pub async fn run_job(j: comms::Job, args: std::sync::Arc<WorkerArguments>) {
    {
        //Test if we need to remove the internal repos because the controller believes they are corrupt
        let lorry_working_area = args
            .mirroring_settings
            .working_area
            .join(j.lorry_name.replace('/', "_"));
        for repo in ["git-a", "git-b"] {
            //TODO should this functionality be placed into the worker library instead perhaps?
            let repo_path = lorry_working_area.join(repo);

            if !repo_path.exists() {
                break;
            }
            let fetch_head = repo_path.join("FETCH_HEAD");
            let delete_this_internal = fetch_head
                .metadata()
                .and_then(|m| m.modified())
                .map(|system_time| {
                    comms::TimeStamp::new(
                        chrono::DateTime::<chrono::Utc>::from(system_time).timestamp(),
                    )
                })
                .map(|last_modified| last_modified < j.purge_cutoff)
                .unwrap_or(false); //err on the side of not doing anything

            if delete_this_internal {
                match std::fs::remove_dir_all(repo_path) {
                    Ok(_) => {}
                    Err(e) => {
                        let error_message = format!("Tried and failed to delete internal repo: we must not have the correct permissions. Error was: {e}");

                        tracing::error!(error_message);
                        update_controller_about_job(
                            j.id,
                            Some(error_message),
                            comms::JobExitStatus::failure(
                                get_lorry_disk_usage(&j.lorry_name, args.as_ref()).await,
                            ),
                            args.as_ref(),
                        )
                        .await;
                        return; // we shouldn't attempt to mirror further.
                    }
                }
            }
        }
    }

    let mut mirror_server_base_url = if let Some(ref token) = args.private_token {
        let mut url = j.mirror_server_base_url;
        if j.insecure.expect("Internal error: It looks like you want to use a remote downstream but `insecure` hasn't been specified") {
            info!("Using http to push to mirror");
            url.set_scheme("http").unwrap_or_else(|_| panic!("Internal error: Failed to set scheme for {url}"));
        } else {
            info!("Using https to push to mirror");
        };
        url.set_username(&args.username.clone().expect("Internal error: private token provided without username - lorry should've caught this earlier!"))
            .expect("Internal error: Lorry failed to apply credentials for downstream server");
        url.set_password(Some(token))
            .expect("Internal error: Lorry failed to apply credentials for downstream server");
        url
    } else if j.mirror_server_base_url.scheme() == "file" {
        j.mirror_server_base_url
    } else {
        info!("Using ssh to push to mirror");
        Url::parse(&format!(
            "ssh://git@{}",
            j.mirror_server_base_url
                .host_str()
                .unwrap_or_else(|| panic!(
                    "Internal error: Lorry passed empty hostname to minion: {}",
                    j.mirror_server_base_url
                ))
        ))
        .expect("Internal error: Failed to build ssh URL")
    };

    if let Some(host_name) = &args.host_name {
        mirror_server_base_url
            .set_host(Some(host_name))
            .expect("Logic error: Failed to set host name specified in worker conf");
    }

    if let Some(port) = args.port {
        mirror_server_base_url
            .set_port(Some(port))
            .expect("Logic error: Failed to set port number specified in worker conf");
    }

    let mut process_handle = create_mirroring_process(
        j.lorry_name.clone(),
        j.lorry_spec,
        mirror_server_base_url,
        args.clone(),
    );
    loop {
        let (error, exit_status) =
            poll_job(&mut process_handle, &j.lorry_name, args.as_ref()).await;
        //update the controller about the current job status
        let kill_signal = update_controller_about_job(
            j.id,
            error.as_ref().map(|e| format!("{:#?}", e)),
            exit_status,
            args.as_ref(),
        )
        .await;
        //if the job completed, return
        tracing::debug!("exit_status:{:?}", exit_status);
        if exit_status.is_finished() {
            tracing::debug!("Worker finished!");
            break;
        }
        // TODO: Eliminate the entire concept of "Ghost Busting" in favour of
        // using timeouts in the job thread.
        if kill_signal {
            tracing::debug!("Received signal to kill job");
            //we received the kill signal from the controller, kill the running process and clean up
            let exit = kill_job(process_handle, &j.lorry_name, args.as_ref()).await;
            tracing::warn!("--RECEIVED KILL SIGNAL FROM CONTROLLER--");
            tracing::debug!("Finally, reporting to controller about killed job");
            update_controller_about_job(
                j.id,
                error.as_ref().map(|e| format!("{:#?}", e)),
                exit,
                args.as_ref(),
            )
            .await;
            break;
        }
    }
}

async fn kill_job(
    process_handle: JoinHandle<Result<(), workerlib::MirroringError>>,
    lorry_name: &str,
    args: &WorkerArguments,
) -> comms::JobExitStatus {
    process_handle.abort();
    // Having aborted the worker process, let's wait until it has terminated before we
    // try and come out of here.
    tracing::debug!("Waiting for aborted task to complete...");
    let _ignored = process_handle.await;
    tracing::debug!("Getting disk usage ready for failure report");
    comms::JobExitStatus::failure(get_lorry_disk_usage(lorry_name, args).await)
    //TODO not too sure if this is correct
}

#[tracing::instrument(skip_all)]
///Returns true if we received the kill signal from the controller
async fn update_controller_about_job(
    job_id: comms::JobId,
    error_message: Option<String>,
    exit_status: comms::JobExitStatus,
    args: &WorkerArguments,
) -> bool {
    let params_to_send = comms::StatusUpdate {
        job_id,
        exit_status,
        error_message,
    };

    match webapp_request(params_to_send, args).await {
        Err(e) => {
            tracing::error!("Error occurred when updating the controller :{}", e);
            false //If we somehow failed to contact the controller, just keep on working, it would make less sense to fail - how would you even tell the controller?.
        }
        Ok(body) => body.kill,
    }
}

///TODO with all these `tracing::error`s, I'm beginning to wonder if this should not just return a Result instead... But we can fail slightly less hard if we return a zero for disk usage
///TODO why does this allow negative values? How do I use negative disk space
/// FIXME this function is failing because we keep passing it  the job "path" which is it's path on the upstream, not its path in the local working area. This means it looks at the wrong (nonexistent) directory
async fn get_lorry_disk_usage(job_spec_path: &str, args: &WorkerArguments) -> comms::DiskUsage {
    let dir_name = args
        .mirroring_settings
        .working_area
        .join(job_spec_path.replace('/', "_"));

    let (out, _err) = match utils::command_wrapper::CommandBuilder::new("du")
        .arg("-sk")
        .execute(&dir_name)
        .await
    {
        Err(e) => {
            tracing::error!("du -sk {:?} failed: {:?}", dir_name, e);
            return comms::DiskUsage::new(0);
        }
        Ok((out, err)) => (out, err),
    };

    let last_word = match out.split_terminator('\n').last() {
        None => {
            tracing::warn!("No output from `du`");
            return comms::DiskUsage::new(0);
        }
        Some(last_line) => last_line.split_whitespace().next(),
    };

    tracing::debug!("last_word:{:?}", out);
    let usage = match last_word {
        None => {
            tracing::warn!("last line of `du` output was empty; can't get disk usage");
            0
        }
        Some(last_word) => last_word
            .parse::<i64>()
            .expect("`du` should never return a non-number value so this unwrap is OK"),
    };

    comms::DiskUsage::new(usage * 1024)
}

//TODO consider changing from a dyn Error into a specific error type
#[tracing::instrument(skip_all)]
async fn webapp_request<P>(
    params_to_send: P,
    args: &WorkerArguments,
) -> Result<P::Response, Box<dyn std::error::Error>>
where
    P: comms::Communication,
{
    //TODO fill in an error type
    //TODO upgrade to HTTPS?
    let client = reqwest::Client::new(); //TODO do we need to make a new client every time?
    let mut url = args
        .controller_address
        .join(P::PATH)
        .expect("Could not create the full request URL");
    url.set_port(Some(args.controller_address.port().unwrap_or(80)))
        .unwrap();
    //FIXME unwrap above, we could error on a bad host
    //TODO What does it *mean* for the error type to be ()?
    tracing::debug!("Sending request to: {}", url);
    let request = client
        .post(url)
        //.header("Content-type", "application/x-www-form-urlencoded") //TODO this is not specifying JSON. The python version does not send JSON, but we are.
        .header("content-type", "application/json")
        .json(&params_to_send) //This shouldn't fail by user error, because the specification of Communication structs should be well-formed
        .timeout(args.controller_timeout);

    //get the response
    let response = request.send().await;

    match response {
        Ok(r) => Ok(r.json::<P::Response>().await?),
        Err(e) => Err(Box::new(e)),
    }
}

#[tracing::instrument(skip_all)]
async fn poll_job(
    process_handle: &mut JoinHandle<Result<(), workerlib::MirroringError>>,
    lorry_name: &str,
    args: &WorkerArguments,
) -> (Option<workerlib::MirroringError>, comms::JobExitStatus) {
    if !process_handle.is_finished() {
        (None, comms::JobExitStatus::Running)
    } else {
        //mirroring process finished

        let result = process_handle.await;

        let mirrors_failed = match result {
            Ok(results) => {results.err()}
            Err(e) => panic!("Underlying `worker` task panicked or was cancelled. This should never happen.\n Error: {}",e),
        };
        tracing::debug!("Getting output logs");

        tracing::debug!("Finished getting logs");
        match mirrors_failed {
            None => {
                (
                    None,
                    comms::JobExitStatus::success(get_lorry_disk_usage(lorry_name, args).await),
                )
                //process succeeded,nothing to report!
            }
            Some(failed) => {
                //There were failures.
                //TODO what if the channel is full, these would halt forever...
                error!(
                    { name = lorry_name },
                    "Mirror failed: {:?}",
                    redact(&failed.to_string())
                );
                tracing::warn!("Mirror failed: {} {:?}", lorry_name, failed);
                // pretty print any error encountered during the mirroring process
                let status =
                    comms::JobExitStatus::failure(get_lorry_disk_usage(lorry_name, args).await);
                (Some(failed), status)
                //TODO get an actual exit code from worker? Not that we were ever generating one...
            }
        }
    }
}

fn create_mirroring_process(
    lorry_name: String,
    lorry_spec: workerlib::LorrySpec,
    mirror_server_base_url: Url,
    args: std::sync::Arc<WorkerArguments>,
) -> JoinHandle<Result<(), workerlib::MirroringError>> {
    //tracing::debug!("Running job {} on {}", j.job_id, j.path,);
    tokio::spawn(async move {
        workerlib::mirror(
            &lorry_name,
            &lorry_spec,
            &mirror_server_base_url,
            &args.mirroring_settings,
        )
        .await
    })
}

///connect to the controller service specified in args.
///go to controller url /1.0/give-me-job. process the response.
///if it is a real job, return it, otherwise None
#[tracing::instrument(skip_all)]
async fn get_new_job(args: &WorkerArguments) -> Option<comms::Job> {
    let params_to_send = comms::JobRequest {
        host: gethostname::gethostname()
            .to_str()
            .expect("My HostName is not a valid string.")
            .to_string(),
        pid: std::process::id(),
    };

    let response = webapp_request(params_to_send, args).await;

    match response {
        Ok(j) => j,
        Err(e) => {
            tracing::warn!(
                "There was an error getting a job from the controller: {}",
                e,
            );
            None
        }
    }
}
