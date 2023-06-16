use std::path::PathBuf;

use clap::Parser;
use distributed::minion::MinionArguments;


//TODO Could use a rewrite on the doc comments here, given they are printed to the user when they ask for --help
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct MinionCommandLineArgs {
    #[arg(long = "webapp-host", default_value = "http://127.0.0.1")]
    controller_address: reqwest::Url, //TODO is this the appropriaete type?

    #[arg(long = "webapp-port", default_value_t = 80)]
    controller_port: u16,

    #[arg(long = "webapp-timeout", default_value_t = 10)]
    timeout: u64,

    #[arg(long = "sleep")]
    sleep: Option<u64>, //if set to 0, or unset, set to random 30-60s

    ///program to run instead of lorry. If none given, then we run lorry itself to mirror.
    ///This exists to allow other implementations of lorry or wrappers around it (i.e for debugging)
    #[arg(long = "lorry-cmd")]
    lorry_command: Option<PathBuf>,

    #[arg(long = "lorry-config")]
    lorry_config_files: Vec<PathBuf>,

    #[arg(
        long = "lorry-working-area",
        default_value = "/home/lorry/working-area"
    )]
    lorry_working_area: PathBuf,

    #[arg(long = "proxy-config")]
    proxy_config: Option<PathBuf>,

    #[arg(long = "downstream-server")]
    downstream_server: Option<String>,
}

impl From<MinionCommandLineArgs> for MinionArguments {
    fn from(value: MinionCommandLineArgs) -> MinionArguments {
        let mut addr = value.controller_address;
        addr.set_port(Some(value.controller_port))
            .expect("Failed to set up controller address: No idea how this could fail");

        MinionArguments {
            controller_address: addr,
            controller_timeout: std::time::Duration::from_secs(value.timeout),
            sleep: std::time::Duration::from_secs(
                if value.sleep.is_some() && value.sleep.unwrap() != 0 {
                    value.sleep.unwrap()
                } else {
                    rand::random::<u64>() % 30 + 30
                },
            ),

            lorry_config_files: value.lorry_config_files,
            lorry_working_area: value.lorry_working_area,
            proxy_config: value.proxy_config,
            downstream_server: value.downstream_server,
        }
    }
}

#[tokio::main]
pub async fn main() {
    //TODO equivalent for logging.info
    let args: MinionArguments = MinionCommandLineArgs::parse().into();
    println!("{:?}", args);

    //TODO break proxy_config out since its not used inside work. Or maybe we dhould move the proxy setup *into* work? Whetever we do, it should probbaly match the controller
    args.proxy_config.iter().for_each(|p| {
        distributed::minion::set_up_proxy(p).ok(); //TODO handle the error this generates by discarding it; at least, this was how the original behaved!
    });

    distributed::minion::work(&args).await
}
