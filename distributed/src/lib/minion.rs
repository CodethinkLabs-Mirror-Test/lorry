use super::comms;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{task::JoinHandle, time::sleep};
#[derive(Debug)]
pub struct MinionArguments {
    pub controller_address: reqwest::Url,

    pub controller_timeout: Duration,

    pub sleep: Duration,

    pub lorry_config_files: Vec<PathBuf>, //TODO it would make sense to have parsed these files before creating the struct, instead of having config-getting

    pub lorry_working_area: PathBuf,

    pub proxy_config: Option<PathBuf>,

    pub downstream_server: Option<String>,
}

pub fn set_up_proxy(config_filename: &Path) -> Result<(), std::io::Error> {
    let proxy_config = std::io::BufReader::new(
        std::fs::OpenOptions::new()
            .read(true)
            .open(config_filename)?,
    );
    let proxy_config = serde_json::from_reader::<_, comms::ProxyConfig>(proxy_config)?;

    comms::setup_proxy(proxy_config);
    Ok(())
}

pub async fn work(args: &MinionArguments) {
    //TODO couldn't we remove the loop? Don't we exit every iteration?
    loop {
        tracing::info!("Getting a new job...");
        match get_new_job(args).await {
            Some(j) => run_job(j, args).await,
            None => {
                //TODO use the proper logging interface
                tracing::info!(
                    "Got no job from the controller, sleeping for {}s",
                    args.sleep.as_secs()
                );
                sleep(args.sleep).await; //TODO from_secs call could be done outside of the loop instead
                                         //TODO could use TimerFuture, which works better woth the async
            }
        }
    }
}

async fn run_job(j: comms::Job, args: &MinionArguments) {
    {
        //Test if we need to remove the internal repos becuase the controller believes they are corrupt
        let lorry_working_area = args
            .lorry_working_area
            .join(&j.lorry_name.replace('/', "_"));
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
                        update_controller_about_job(
                            j.id,
                           format!( "Tried and failed to delete internal repo: we must not have the correct permsissions. Error was: {e}"),
                            comms::JobExitStatus::failure(get_lorry_disk_usage(&j.lorry_name, args).await),
                            args,
                        ).await;
                    }
                }
            }
        }
    }

    let (mut process_handle, mut tx, mut rx, v) =
        create_mirroring_process(j.lorry_name.clone(), j.lorry_spec, args).await;
    //TODO try to get around this clone; it exists almost entirely becuase kill_job takes the lorry name too - and that's not a commonly used path, while polling is going to happen all the time!

    loop {
        let (logging, exit_status) = poll_job(
            &mut process_handle,
            &j.lorry_name,
            &mut rx,
            &mut tx,
            v,
            args,
        )
        .await;
        //update the controller about the current job ststus
        let kill_signal = update_controller_about_job(j.id, logging, exit_status, args).await;
        //if the job completed, return
        tracing::debug!("exit_status:{:?}", exit_status);
        if exit_status.is_finished() {
            //do NOT poll process_handle here, this would be polling a completed future which will cause a crash
            //TODO There must be a more robust way to structure this; we're checking on  a second value to know things about the first.
            //TODO perhaps pass the future into poll job and pass out either a JobExitStatus or a handle?
            tracing::debug!("Worker finished!");
            break;
        }
        if kill_signal {
            tracing::debug!("Recieved signal to kill job");
            //we recieved the kill signal from the controller, kill the running process and clean up
            //From the original:
            /*
            # FIXME: The job may have produced more output while
            # we were talking to WEBAPP. We are not polling the
            # process again, here. This should be fixed. However,
            # since the process may be in an unkillable state (D
            # state, for example), we also can't wait here until
            # it actually dies. Thus, this needs thinking.
            */
            let exit = kill_job(process_handle, &j.lorry_name, args).await;
            drop(tx);
            rx.close();
            let remaining_log = {
                let mut b = Vec::new();
                while let Some((l, msg)) = rx.recv().await {
                    b.push(format!("{}:{}", l, msg));
                }
                b.join("\n")
            };

            update_controller_about_job(j.id, remaining_log, exit, args).await;
            break;
        }
    }
}

async fn kill_job(
    process_handle: JoinHandle<Result<(), workerlib::MirroringError>>,
    lorry_name: &str,
    args: &MinionArguments,
) -> comms::JobExitStatus {
    process_handle.abort();
    comms::JobExitStatus::failure(get_lorry_disk_usage(lorry_name, args).await)
    //TODO not too sure if this is correct
}

#[tracing::instrument]
///Retunrs true if we recieved the kill signal from the controller
async fn update_controller_about_job(
    job_id: comms::JobId,
    log: String,
    exit_status: comms::JobExitStatus,
    args: &MinionArguments,
) -> bool {
    let params_to_send = comms::StatusUpdate {
        job_id,
        exit_status,
        stdout: log,
    };

    match webapp_request(params_to_send, args).await {
        Err(e) => {
            tracing::error!("Error occurred when updating the controller :{}", e);
            false //TODO not 100% that this is the correct response to give but it seems logical looking at the original.
        }
        Ok(body) => body.kill,
    }
}

///TODO with all these `tracing::error`s, I'm begiinning to qwonder if this should nto just return a Result instead... But we can fgail slightly less ahrd if we return a zero for disk usage
///TODO why does this allow negative values? How do I use negative disk space
/// FIXME this function is failing because we keep passing it  the job "path" which is it's path on the ustream, not its path in the local working area. This means it looks at the wrong (nonexistent) directory
async fn get_lorry_disk_usage(job_spec_path: &str, args: &MinionArguments) -> comms::DiskUsage {
    let dir_name = args
        .lorry_working_area
        .join(job_spec_path.replace('/', "_"));

    let (out, _err) = match utils::command_wrapper::CommandBuilder::new("du")
        .arg("-sk")
        .execute(&dir_name, |s| async move { tracing::debug!(s) })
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
#[tracing::instrument]
async fn webapp_request<P>(
    params_to_send: P,
    args: &MinionArguments,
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
        .body(serde_json::to_string(&params_to_send).unwrap()) //This shouldn't fail by user error, becuase the specification of Communication structs should be well-formed
        .timeout(args.controller_timeout);

    //get the response
    let response = request.send().await;

    match response {
        //FIXME multiple unwraps here
        Ok(r) => {
            let text = r.text().await.unwrap();
            //tracing::debug!("{}", text);
            Ok(serde_json::from_str::<P::Response>(&text).unwrap())

            //TODO this may not be true; for example, could be an error type!
        }
        Err(e) => Err(Box::new(e)),
    }
}

//TODO restructre return value becuase so far there's a pile of guard values here
#[tracing::instrument]
async fn poll_job(
    process_handle: &mut JoinHandle<Result<(), workerlib::MirroringError>>,
    lorry_name: &str,
    process_output: &mut logging::Reciever,
    tx: &mut logging::Sender,
    verbose: bool, //TODO don't like the way I'm passing around this lone bool just so I can call progress on the last messages I drain
    args: &MinionArguments,
) -> (String, comms::JobExitStatus) {
    if !process_handle.is_finished() {
        //The mirroring process is still running
        //fetch output from it
        let output =
        //TODO docs say that if the timout happens first, then the future is *cancelled*. Does this mean process_output is dropped,or that the next message is lost, or that it is reverted to the previous state?
            match tokio::time::timeout(Duration::from_secs(10), process_output.recv()).await {
                Ok(results) => match results {
                    Some((log_level, msg)) => format!("{}:{}", log_level, msg),
                    None => panic!("Minion message channel was closed! This shouldn't ever happen."), //The channel was closed. This should never happen, since it requires `worker` to panic (it's a library, it shouldn't), or be cancelled (we don't cancel it)
                },
                Err(_) => {
                    // There was no output to fetch from the task. TODO do verify re: cancellation mentioned above, how does it affect the process_output handle?
                    "".to_string()
                },
            };
        (output, comms::JobExitStatus::Running)
    } else {
        //miroring process finished

        //drain the message buffer and send everything to to the controller
        //TODO originally, this was done is 1024-byte chunks. why?
        let result = process_handle.await;

        let mirrors_failed = match result {
            Ok(results) => {results.err()}

            // Docs suggest this case occurs when the task was cancelled or panicked. 
            // We don't cancel our own tasks, so this only occurs during a panic.
            // We shouldn't get panics from the task, since it's just calling library code, which should *never* panic 
            // So this path should NEVER be hit
            Err(e) => panic!("Underlying `worker` task panicked or was cancelled. This should never happen.\n Error: {}",e),
        };
        tracing::debug!("Getting output logs");
        let mut output = vec![]; //TODO give this an initial capcity because we know that there can't be more than a certain amount of messages in the buffer
        while let Ok((lvl, msg)) = process_output.try_recv() {
            output.push(format!("{}:{}", lvl, msg));
        }

        tracing::debug!("Finished getting logs");
        let r = match mirrors_failed {
            None => {
                comms::JobExitStatus::success(get_lorry_disk_usage(lorry_name, args).await)
                //process suceeded,nothing to report!
            }
            Some(failed) => {
                //There were failures.
                //TODO what if the channel is full, these would halt forever...

                logging::progress(
                    "Mirror failed.", //TODO would we add a "Warn" level to logging to highlight these?
                    verbose,
                    tx,
                )
                .await;
                logging::progress(format!("{:?}: {:?}", lorry_name, failed), verbose, tx).await;

                comms::JobExitStatus::failure(get_lorry_disk_usage(lorry_name, args).await)
                //TODO get an actual exit code from worker? Not that we were ever generating one...
            }
        };

        while let Ok((lvl, msg)) = process_output.try_recv() {
            output.push(format!("{}:{}", lvl, msg));
        }

        let output = output.join("\n");
        (output, r)
    }
}

async fn create_mirroring_process(
    lorry_name: String,
    lorry_spec: workerlib::LorrySpec,
    args: &MinionArguments,
) -> (
    JoinHandle<Result<(), workerlib::MirroringError>>,
    logging::Sender,
    logging::Reciever,
    bool,
) {
    //TODO at least hoist this out up to work()... That would mean we don't have to constantly reparse the files every time wer get a job
    //TODO but then that would mean we can't update the config between jobs. Is that a desired behaviour?
    //TODO If we still want that, we could have an explicit "update the config" command, perhaps, to be run when you modify config? It would just save a bit of repeated disk reads
    let (worker_args, _, _, _, _, tx, rx) = {
        workerlib::combine_configs::combine_configs(
            args.lorry_config_files
                .iter()
                .filter_map(|p: &PathBuf| {
                    let r = fs::OpenOptions::new().read(true).open(p);

                    if r.is_err() {
                        tracing::warn!("The config file {} could not be opened.", p.display());
                        return None;
                    }
                    let file = r.unwrap(); //This unwrap is OK since we just checked r is not err
                    let r: Result<workerlib::combine_configs::ConfigFile, _> =
                        serde_ini::from_read(file);
                    //TODO also read from YAML files, is anyone is using them?
                    if r.is_err() {
                        tracing::warn!(
                            "The config file {} was invalid: {:?}",
                            p.display(),
                            r.err()
                        );
                        return None;
                    }
                    //eprintln!("The config file content:{:?}.", r);
                    r.ok()
                })
                .map(|c| c.config)
                .chain(std::iter::once(
                    workerlib::combine_configs::PartialArguments {
                        working_area: Some(args.lorry_working_area.clone()), // given we know the usage of the partialArguments will not outlive `mirror`, could we try to avoid this clone?
                        mirror_server_base_push_url: args.downstream_server.clone(),
                        mirror_server_base_fetch_url: args.downstream_server.clone(),
                        pull_only: None,
                        verbose: None,
                        repack: None,
                        bundle: None,
                        bundle_dest: None,
                        tarball: None,
                        tarball_destination: None,
                        keep_multiple_backups: None,
                        push_options: None,
                        check_certs: None,
                        test_parsing_only: None,
                        log: None,
                        log_level: None,
                    },
                )),
        )
    };

    //tracing::debug!("Running job {} on {}", j.job_id, j.path,);

    let v = worker_args.verbose_logging;

    //TODO don't make use of binary_woker::handle_lorries. Use workerlib::mirror,
    //TODO but that means code duplication, wouldn't it?
    //TODO perhaps make verbose = false? Anytime it's used, we're getting data logged *anyway*
    let mirror_process_handle =
        tokio::spawn(
            async move { workerlib::mirror(&lorry_name, &lorry_spec, &worker_args).await },
        );

    (mirror_process_handle, tx, rx, v)
}

///connect to the controller service specified in args.
///go to controller url /1.0/give-me-job. process the response.
///if it is a real job, return it, otherwise None
#[tracing::instrument]
async fn get_new_job(args: &MinionArguments) -> Option<comms::Job> {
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
