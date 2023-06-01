use clap::{Parser, ValueEnum};

use logging::progress;
use serde::Deserialize;
use std::{
    fs::{self},
    path::PathBuf,
};

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug, Deserialize)]
enum FirstNeverAlways {
    #[serde(rename = "first")]
    First,

    #[serde(rename = "never")]
    Never,

    #[serde(rename = "always")]
    Always,
}

impl From<FirstNeverAlways> for workerlib::WhenToOperate {
    fn from(value: FirstNeverAlways) -> Self {
        match value {
            FirstNeverAlways::First => workerlib::WhenToOperate::First,
            FirstNeverAlways::Never => workerlib::WhenToOperate::Never,
            FirstNeverAlways::Always => workerlib::WhenToOperate::Always,
        }
    }
}

#[derive(Parser, Debug, Deserialize, Clone)]
#[command(author, version, about, long_about = None)]
struct Settings {
    ///Directory for holding intermediate git repos and other internal data (default: workd/)
    #[arg(long = "working-area", short = 'w')]
    #[serde(rename = "working-area")]
    working_area: Option<PathBuf>,

    ///base URL to use for pushing to mirror server
    #[arg(long = "mirror-base-url-push")]
    #[serde(rename = "mirror-base-url-push")]
    mirror_server_base_push_url: Option<String>,

    ///base URL to use for fetching from mirror server
    #[arg(long = "mirror-base-url-fetch")]
    #[serde(rename = "mirror-base-url-fetch")]
    mirror_server_base_fetch_url: Option<String>,

    ///only pull from upstreams, do not push to mirror server (default:disabled)
    #[arg(long = "pull-only")]
    #[serde(rename = "pull-only")]
    pull_only: Option<BooleanSynonym>,

    ///report to STDOUT (default:disabled)
    #[arg(long = "verbose", short)]
    #[serde(rename = "verbose")]
    verbose: Option<BooleanSynonym>,

    ///repack git repos when an import has been updaed (default:enabled)
    #[arg(long = "repack")]
    #[serde(rename = "repack")]
    repack: Option<BooleanSynonym>,

    //TODO Conversation with benbrown about https://gitlab.com/CodethinkLabs/lorry/lorry/-/issues/32 suggeted that we remove the tarball and bundle options as they are purely historical and unused
    ///create bundles of git repositories. `first` will only bundle if there is not already a bundle in BUNDLES (default:first)
    #[arg(value_enum, long = "bundle")]
    #[serde(rename = "bundle")]
    bundle: Option<FirstNeverAlways>,

    ///put created bundles in BUNDLES
    #[arg(long = "bundle-dest")]
    #[serde(rename = "bundle-dest")]
    bundle_dest: Option<PathBuf>,

    ///create tarballs of git repositories. `first` will only tar if there is not already a tarball in TARBALLS (default:first)
    #[arg(value_enum, long = "tarball")]
    #[serde(rename = "tarball")]
    tarball: Option<FirstNeverAlways>,

    ///put created tarballs in DIR (default: git-tars/)
    #[arg(long = "tarball-dest")]
    #[serde(rename = "tarball-dest")]
    tarball_destination: Option<PathBuf>,

    ///keep multiple timestamped backups (default:disabled)
    #[arg(long = "keep-multiple-backups")]
    #[serde(rename = "keep-multiple-backups")]
    keep_multiple_backups: Option<BooleanSynonym>,

    ///option for `git push` to pass to the optional server
    #[arg(long = "push-option")]
    #[serde(rename = "push-option")]
    push_options: Option<Vec<String>>,

    ///validate SSL/TLS server certifications (default:enabled)
    #[arg(long = "check-certificates")]
    #[serde(rename = "check-certificates")]
    check_certs: Option<BooleanSynonym>,

    ///validate `.lorry` files only, do not carry out mirroring operations. (default:disabled)
    #[arg(long = "test-parsing-only")]
    #[serde(rename = "test-parsing-only")]
    test_parsing_only: Option<BooleanSynonym>,

    /// The file to which to log to. Use "stderr" to output to standard error, or leave unspecified to suppress logging.
    /// options: "stderr", "none","syslog" (TODO not implemented), or a file path (TODO not implemented)
    #[arg(long = "log")]
    #[serde(rename = "log")]
    log: Option<String>,

    /// threshold of logging messages. Messages belew this level are suppressed
    /// One of "debug","info","warning","error","critical","fatal"
    /// TODO note that we only ever use "DEBUG", so we can probably drop or simplify this
    #[arg(long = "log-level")]
    #[serde(rename = "log-level")]
    log_level: Option<LogLevel>,
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug, Deserialize)]
enum BooleanSynonym {
    #[serde(rename = "true")]
    True,
    #[serde(rename = "false")]
    False,
    #[serde(rename = "yes")]
    Yes,
    #[serde(rename = "no")]
    No,
}

impl From<BooleanSynonym> for bool {
    fn from(value: BooleanSynonym) -> Self {
        match value {
            BooleanSynonym::True => true,
            BooleanSynonym::False => false,
            BooleanSynonym::Yes => true,
            BooleanSynonym::No => false,
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug, Deserialize)]
enum LogLevel {
    #[serde(rename = "debug")]
    Debug,
    #[serde(rename = "info")]
    Info,
    #[serde(rename = "warning")]
    Warning,
    #[serde(rename = "error")]
    Error,
    #[serde(rename = "critical")]
    Critial,
    #[serde(rename = "fatal")]
    Fatal,
}

//TODO note that the only logging level we actually use inside lorry is DEBUG. We should be able to throw a lot out of this
impl From<LogLevel> for tracing_subscriber::filter::LevelFilter {
    fn from(value: LogLevel) -> Self {
        match value {
            LogLevel::Debug => tracing_subscriber::filter::LevelFilter::DEBUG,
            LogLevel::Info => tracing_subscriber::filter::LevelFilter::INFO,
            LogLevel::Warning => tracing_subscriber::filter::LevelFilter::WARN,
            LogLevel::Error => tracing_subscriber::filter::LevelFilter::ERROR,
            LogLevel::Critial => tracing_subscriber::filter::LevelFilter::ERROR,
            LogLevel::Fatal => tracing_subscriber::filter::LevelFilter::ERROR,
        }
    }
}

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Arguments {
    #[command(flatten)]
    settings: Settings,

    ///extra config files that can contain fragments of arguments
    #[arg(long = "config")]
    config_files: Vec<PathBuf>,

    #[arg()]
    lorry_specification_files: Vec<PathBuf>,
}
impl Default for Settings {
    fn default() -> Settings {
        Settings {
            working_area: Some(PathBuf::from("workd")),
            mirror_server_base_push_url: Some("".to_string()),
            mirror_server_base_fetch_url: Some("".to_string()),
            pull_only: Some(BooleanSynonym::False),
            verbose: Some(BooleanSynonym::False),
            repack: Some(BooleanSynonym::True),
            bundle: Some(FirstNeverAlways::First),
            bundle_dest: Some(std::env::current_dir().unwrap()),
            tarball: Some(FirstNeverAlways::First),
            tarball_destination: Some(PathBuf::from("git-tars")),
            keep_multiple_backups: Some(BooleanSynonym::False),
            push_options: Some(vec![]),
            check_certs: Some(BooleanSynonym::True),
            test_parsing_only: Some(BooleanSynonym::False),
            log: None,
            log_level: Some(LogLevel::Info),
        }
    }
}

///creates the path if required and returns the absolute version of the path
fn ensure_path_exists(path: &PathBuf) -> PathBuf {
    fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}

//This struct eixts to get around how the INI-formatted config files are formatted; i.e the [config] header.
#[derive(Debug, Deserialize, Clone)]
struct ConfigFile {
    config: Settings,
}
/// read the config files in order, and fetch settings from them; the most recently set value for a setting is the final value, with teh values specified at the CLI taking highest priority.
fn process_arguments(args: Arguments) -> (workerlib::Arguments, Vec<PathBuf>, bool, bool) {
    let config_files = vec![PathBuf::from("/etc/lorry.conf")]
        .into_iter()
        .chain(args.config_files)
        .filter_map(|p| {
            let r = fs::OpenOptions::new().read(true).open(&p);

            if r.is_err() {
                eprintln!("The config file {} could not be opened.", p.display());
                return None;
            }

            let file = r.unwrap();
            let r: Result<ConfigFile, _> = serde_ini::from_read(file);
            //TODO also read from YAML files, is anyone is using them?
            if r.is_err() {
                eprintln!("The config file {} was invalid: {:?}", p.display(), r.err());
                return None;
            }
            //eprintln!("The config file content:{:?}.", r);
            r.ok()
        })
        .map(|c| c.config)
        .chain(std::iter::once(args.settings));

    let final_args = config_files.fold(Settings::default(), |acc, cur| Settings {
        working_area: cur.working_area.or(acc.working_area),
        mirror_server_base_push_url: cur
            .mirror_server_base_push_url
            .or(acc.mirror_server_base_push_url),
        mirror_server_base_fetch_url: cur
            .mirror_server_base_fetch_url
            .or(acc.mirror_server_base_fetch_url),
        pull_only: cur.pull_only.or(acc.pull_only),
        verbose: cur.verbose.or(acc.verbose),
        repack: cur.repack.or(acc.repack),
        bundle: cur.bundle.or(acc.bundle),
        bundle_dest: cur.bundle_dest.or(acc.bundle_dest),
        tarball: cur.tarball.or(acc.tarball),
        tarball_destination: cur.tarball_destination.or(acc.tarball_destination),
        keep_multiple_backups: cur.keep_multiple_backups.or(acc.keep_multiple_backups),
        push_options: cur.push_options.or(acc.push_options), //TODO should push-options be concatted? old cliapp code didn't, but maybe that is more logical
        check_certs: cur.check_certs.or(acc.check_certs),
        test_parsing_only: cur.test_parsing_only.or(acc.test_parsing_only),
        log: cur.log.or(acc.log),
        log_level: cur.log_level.or(acc.log_level),
    });

    let log_level = if final_args.log == None {
        LogLevel::Fatal
    } else {
        final_args.log_level.unwrap_or(LogLevel::Fatal)
    };

    let base_subscriber = tracing_subscriber::fmt()
        .with_max_level(log_level)
        .with_target(false)
        .with_file(false)
        .with_line_number(false)
        .with_level(true)
        .pretty();
    //TODO: the logging related items could logically be moved into the `logging` crate, so that the moment something esle starts using the tracing functionality
    match final_args.log {
        None => base_subscriber.with_writer(std::io::sink).init(),
        Some(s) => match s.as_str() {
            "stderr" => base_subscriber.with_writer(std::io::stderr).init(),
            "syslog" => todo!("Syslog is not a valid log type yet"),
            "none" => base_subscriber.with_writer(std::io::sink).init(),
            _ => todo!("files are not valid log types yet"),
        },
    };

    //these unwraps are OK becuase all the defaults are non-None
    (
        workerlib::Arguments {
            working_area: ensure_path_exists(&final_args.working_area.unwrap()),
            mirror_server_base_push_url: final_args.mirror_server_base_push_url.unwrap(),
            mirror_server_base_fetch_url: final_args.mirror_server_base_fetch_url.unwrap(),
            pull_only: final_args.pull_only.unwrap().into(),
            verbose_logging: final_args.verbose.unwrap().into(),
            repack: final_args.repack.unwrap().into(),
            should_we_bundle: final_args.bundle.unwrap().into(),
            bundle_destination: final_args
                .bundle_dest
                .unwrap_or(std::env::current_dir().unwrap()), //TODO yes, this is disgusting, but we're going to drop this soon anyway, and I needed to do it to stop clap yelling at me that I "need" this argument during the interoperation testing
            should_we_tarball: final_args.tarball.unwrap().into(),
            tarball_destination: ensure_path_exists(&final_args.tarball_destination.unwrap()),
            keep_multiple_backups: final_args.keep_multiple_backups.unwrap().into(),
            push_options: final_args.push_options.unwrap(),
            check_ssl_certificates: final_args.check_certs.unwrap().into(),
        },
        args.lorry_specification_files,
        final_args.test_parsing_only.unwrap().into(),
        final_args.verbose.unwrap().into(),
    )
}

fn main() {
    let args = Arguments::parse();

    //println!("{:?}", args);
    let (mirroring_args, lorry_specification_files, test_parsing_only, verbose) =
        process_arguments(args);
    //println!("Mirroring args:{:?}", mirroring_args);
    //println!("topo args:{:?}", test_parsing_only);

    let mut failure: bool = false;
    let mut failed_to_read = vec![];

    let lorry_results = lorry_specification_files
        .iter()
        .map(|f| (fs::read_to_string(f), f))
        .filter_map(|(r, p)| match r {
            Ok(s) => Some((s, p)),
            Err(e) => {
                failed_to_read.push((p, e));
                None
            }
        })
        .collect::<Vec<_>>();

    if !failed_to_read.is_empty() {
        failure = true;
        progress(
            &format!("{} lorry files could not be read:", failed_to_read.len()),
            verbose,
        );
        for (filename, error) in failed_to_read {
            progress(&format!("{:?}: {:?}", filename, error), verbose);
        }
    }

    let mut failed_to_parse = vec![];
    let lorry_results = lorry_results
        .iter()
        .filter_map(|(s, path)| match workerlib::extract_lorry_specs(s) {
            Ok(extracted_lorries) => Some((extracted_lorries, path)),
            Err(e) => {
                failed_to_parse.push((path, e));
                None
            }
        })
        .collect::<Vec<_>>();

    if !failed_to_parse.is_empty() {
        failure = true;
        progress(
            &format!("{} lorry files could not be parsed:", failed_to_parse.len()),
            verbose,
        );
        for (filename, error) in failed_to_parse {
            progress(&format!("{:?}: {:?}", filename, error), verbose);
        }
    }

    if test_parsing_only {
        std::process::exit(0);
    }

    let lorry_results = lorry_results.iter().flat_map(|(lorries, path)| {
        lorries
            .iter()
            .map(|(repo_name, lorry)| {
                (repo_name, workerlib::mirror(repo_name, lorry, &mirroring_args))
            })
            .collect::<Vec<_>>()
    });

    let mirrors_failed = lorry_results
        .filter_map(|r| r.1.err().map(|e| (r.0, e)))
        .collect::<Vec<_>>();

    if !mirrors_failed.is_empty() {
        failure = true;
        progress(
            &format!("{} mirrors failed:", mirrors_failed.len()),
            verbose,
        );
        for (filename, error) in mirrors_failed {
            progress(&format!("{:?}: {:?}", filename, error), verbose);
        }
    }

    if failure {
        std::process::exit(1);
    } else {
        std::process::exit(0);
    }
}
