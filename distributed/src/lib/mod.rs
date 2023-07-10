use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use axum::{
    routing::{get, post},
    Router,
};

use tracing_subscriber::{prelude::*, Layer};

use sqlx::migrate::MigrateDatabase;

pub mod give_job;
pub mod state_db;
mod update_lorry_status;

//TODO make these pub(crate) instead and figure out which types specifically need to be made public
pub mod comms;
pub mod downstream;
pub mod hosts;
pub mod list_jobs;
pub mod list_lorries;
pub mod minion;
pub mod purge_repo;
pub mod read_config; //TODO it's pub so we can test, find a way to make this non-pub again
pub mod remove_ghost_jobs;
pub mod report_errors;

pub mod health_check;

use comms::Communication;

pub struct ControllerComponents {
    pub router: Router,
    pub writer: tokio::task::JoinHandle<()>,
    pub logger_lifetime: tracing::subscriber::DefaultGuard,
}

//TODO should DB setup be here? This breaking up just really exists for testing puposes anyway...
pub async fn app(db_url: &str, app_settings: ControllerSettings) -> ControllerComponents {
    if !sqlx::Sqlite::database_exists(db_url).await.unwrap() {
        sqlx::Sqlite::create_database(db_url).await.unwrap();
    }

    let pool = state_db::StateDatabase::connect(db_url)
        .await
        .expect("Could not connect to the database");

    let pool = Arc::new(pool);

    tracing::info!("finished connecting to DB");
    let (writer_handle, tracer_lifetime) = create_logger(pool.clone());

    let router = Router::new()
        .route(
            comms::StatusUpdate::PATH,
            post(update_lorry_status::update_lorry_status),
        )
        .route(comms::JobRequest::PATH, post(give_job::give_job_to_worker))
        .route(read_config::PATH, get(read_config::read_config))
        .route(list_lorries::PATH, get(list_lorries::list_all_lorries))
        .route(list_jobs::PATH, get(list_jobs::list_all_jobs))
        .route(purge_repo::PATH, post(purge_repo::purge_repo))
        .route(
            remove_ghost_jobs::PATH,
            get(remove_ghost_jobs::remove_ghost_jobs),
        )
        .route(report_errors::PATH, get(report_errors::report_errors))
        .route(health_check::PATH, get(health_check::health_check))
        .with_state((pool, app_settings));

    ControllerComponents {
        router,
        writer: writer_handle,
        logger_lifetime: tracer_lifetime,
    }

    //TODO shouldn't I change the 1.0's to 2.0's, given this is, well, Lorry 2? Or even drop them all together?
}

#[derive(Clone, Debug)]
pub struct ControllerSettings {
    pub downstream: downstream::Downstream, //TODO as it stands, we open a session (say, of a gitlab connection) and hold it while the program runs, rather than only opening and closing when needed. Is this the best practice to follow?

    pub configuration_directory: PathBuf,

    ///URL the configuartions are stored at
    pub confgit_url: String, //TODO make it a URL type?

    ///branch of the repo containing the config
    pub confgit_branch: String,
}

//TODO place this in some common functions module
/// This is used so we can return sqlx::Error s wrapped nicely as a JSON value
pub(crate) fn dump_debug<S>(val: impl std::fmt::Debug, s: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    s.serialize_str(&format!("{:?}", val))
}

fn create_logger(
    db: Arc<state_db::StateDatabase>,
) -> (
    tokio::task::JoinHandle<()>,
    tracing::subscriber::DefaultGuard,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    let subscriber = tracing_subscriber::registry()
        //.with(fmt::Layer::new().with_writer(std::io::stderr))
        .with(
            Logger::new(tx).with_filter(tracing_subscriber::filter::filter_fn(|m| {
                m.level() == &tracing::Level::WARN
                    || m.level() == &tracing::Level::ERROR
                    || m.is_span()
            })),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_span_events(
                    tracing_subscriber::fmt::format::FmtSpan::NEW
                        | tracing_subscriber::fmt::format::FmtSpan::CLOSE,
                )
                .with_file(true)
                .with_line_number(true)
                .with_filter(tracing_subscriber::filter::filter_fn(|m| {
                    m.level() != &tracing::Level::TRACE
                })),
        );

    let g = tracing::subscriber::set_default(subscriber);

    (
        tokio::task::spawn(async move {
            while let Some(e) = rx.recv().await {
                db.record_error(&e.error_message, &e.endpoint, e.for_lorry, e.timestamp)
                    .await
                    .ok();
            }

            tracing::warn!("Lorry-controller DB writer task died!")
        }),
        g,
    )
}

struct Logger {
    tx: tokio::sync::mpsc::UnboundedSender<ErrorLog>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct ErrorLog {
    pub error_message: String,
    pub endpoint: String,
    pub timestamp: comms::TimeStamp,
    pub for_lorry: Option<comms::LorryPath>,
}
impl Logger {
    pub fn new(tx: tokio::sync::mpsc::UnboundedSender<ErrorLog>) -> Self {
        Self { tx }
    }
}

struct ConcatVisitor<'a> {
    concatted: BTreeMap<&'a str, String>,
}

impl ConcatVisitor<'_> {
    pub fn new() -> Self {
        ConcatVisitor {
            concatted: BTreeMap::new(),
        }
    }
}

impl tracing::field::Visit for ConcatVisitor<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        //if two fields have the same name, this can overwrite the first.
        //however, I don't think tracing events allow that to occur in the first place, so this should be OK
        self.concatted.insert(field.name(), format!("{:?}", value));
    }
}

impl<S> tracing_subscriber::Layer<S> for Logger
where
    S: tracing::Subscriber,
{
    fn on_event(&self, event: &tracing::Event<'_>, ctx: tracing_subscriber::layer::Context<'_, S>) {
        let mut concat_visitor = ConcatVisitor::new();
        event.record(&mut concat_visitor);

        //eprintln!("# of fields: {}", concat_visitor.concatted.len());

        //TODO what about other fields? We aren't recording them, if the caller happens to give them...
        //TODO also use CTX to get the span this occured in
        //TODO turns out we can't actually do that since tracing doesn't store that into; the subscriber has to implement keeping track of that!
        let lorry_we_errored_on = concat_visitor.concatted.remove("lorry");

        let endpoint_we_errored_on = concat_visitor.concatted.remove("endpoint");

        let message = concat_visitor
            .concatted
            .remove("message")
            .expect("tracing log can't not have a message");

        let message = ErrorLog {
            error_message: message,
            endpoint: endpoint_we_errored_on.unwrap_or("".to_string()),
            timestamp: comms::TimeStamp::new(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("This should not be run on pre-1970 times")
                    .as_secs()
                    .try_into()
                    .expect("timestamp too big, consider upping the size of internal timestamps!"),
            ),
            for_lorry: lorry_we_errored_on.map(comms::LorryPath::new),
        };
        self.tx.send(message).expect("Logger reciever shouldn't be dropped; it's in a loop it can only exit if this transmitter is dropped!")
    }
}
