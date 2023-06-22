use std::path::PathBuf;

use clap::Parser;
use distributed::minion::MinionArguments;

//TODO Could use a rewrite on the doc comments here, given they are printed to the user when they ask for --help
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct MinionCommandLineArgs {
    #[command(flatten)]
    settings: workerlib::combine_configs::PartialArguments,

    /// The URL the controller is listening on
    #[arg(long = "controller-address", default_value = "http://127.0.0.1")]
    controller_address: reqwest::Url, //TODO is this the appropriaete type?

    /// The port the controller is listening on
    #[arg(long = "controller-port", default_value_t = 80)]
    controller_port: u16,

    /// The timout to set for requests to the controller
    #[arg(long = "controller-timeout", default_value_t = 10)]
    timeout: u64,

    /// How long to wait between requests to the controller upon recieving a message that there are no jobs.
    /// Exlcuding this value, or setting it to 0, gives this a random value between 30 and 60 seconds.
    #[arg(long = "sleep")]
    sleep: Option<u64>, //if set to 0, or unset, set to random 30-60s

    //TODO this is the same as settings.mirror_server_base_push_url: I'd like to rename the latter and have it replace this because it's such an awful name
    // It's rather difficult to figure out what it means. But that would require making the `lorry` binary not drop-in... is that important anymore?
    // Then again, we'd like to axe some features so it isn't 1:1 anyway...
    /// Address of the server to push repositories to.
    #[arg(long = "downstream-server")]
    downstream_server: Option<String>,

    /// Can specify further configuration in this file. Options here correspond to most of the options that can be used on the command line
    /// With the exception of `controller-address`, `controller-port`, `controller-timeout`, and `sleep`
    #[arg(long = "lorry-config")]
    lorry_config_file: Option<PathBuf>,
}

impl From<MinionCommandLineArgs> for (MinionArguments, logging::Reciever) {
    fn from(value: MinionCommandLineArgs) -> (MinionArguments, logging::Reciever) {
        let mut addr = value.controller_address;
        addr.set_port(Some(value.controller_port))
            .expect("Failed to set up controller address: No idea how this could fail");

        let (mirroring_settings, _, _, _, _, _, rx) = workerlib::combine_configs::combine_configs(
            std::iter::once(
                value
                    .lorry_config_file
                    .and_then(|p| {
                        let r = std::fs::OpenOptions::new().read(true).open(&p);

                        if r.is_err() {
                            tracing::warn!("The config file {} could not be opened.", p.display());
                            return None;
                        }
                        let file = r.unwrap(); //This unwrap is OK since we just checked r is not err
                        let r: Result<workerlib::combine_configs::ConfigFile, _> =
                            serde_ini::from_read(file);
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
                    .map(|c| c.config),
            )
            .flatten()
            .chain(std::iter::once(value.settings)),
        );

        (
            MinionArguments {
                mirroring_settings: mirroring_settings,
                controller_address: addr,
                controller_timeout: std::time::Duration::from_secs(value.timeout),
                sleep: std::time::Duration::from_secs(
                    if value.sleep.is_some() && value.sleep.unwrap() != 0 {
                        value.sleep.unwrap()
                    } else {
                        rand::random::<u64>() % 30 + 30
                    },
                ),
            },
            rx,
        )
    }
}

#[tokio::main]
pub async fn main() {
    //TODO equivalent for logging.info
    let (args, mut rx) = MinionCommandLineArgs::parse().into();
    println!("{:?}", args);

    tracing_subscriber::fmt()
        .with_file(true)
        .with_line_number(true)
        .with_max_level(tracing::Level::DEBUG)
        .without_time()
        .compact()
        .try_init()
        .ok();

    distributed::minion::work(args, &mut rx).await
}
