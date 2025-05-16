//!
//! Logging for Lorry
//!

use tracing::{level_filters::LevelFilter, Level};
use tracing_subscriber::{fmt, prelude::*, registry};

/// Setup tracing with either a log file or in terminal
///
/// Specify a tracing level depending on your preference for
/// * `ERROR`: Information on errors causing Lorry to panic
/// * `WARN`: Errors that are not critical to Lorry
/// * `INFO`: General Lorry logs
/// * `DEBUG`: Include the diagnostics above + debug logs
/// * `TRACE`: All diagnostics
///
/// Note: We are using tracing span names unconventionally, naming them
/// `job` `config`. We do not require the full call stack to be displayed.
pub fn init_logger(log_level: Level) -> Result<(), std::io::Error> {
    // Redact sensitive user data
    let formatter = fmt::format::debug_fn(|writer, field, value| {
        let field_str = format!("{:?}", value);
        write!(
            writer,
            "{}: {}",
            field,
            workerlib::redact::redact(&field_str)
        )
    });

    // Note: Layers can be type erased using .boxed() and pushed to a vector
    // to enable multiple layers in the global subscriber. Configuration for
    // how a layer consumes traces will not affect other layers unless specified.

    let fmt = fmt::layer()
        .with_line_number(true)
        .with_level(true)
        .with_thread_ids(true)
        .compact()
        .fmt_fields(formatter);

    // TODO: Experiment with tracing-flame for a flame graph and expose as a
    // command line argument.

    // Register global subscriber
    registry()
        .with(fmt.with_filter(LevelFilter::from_level(log_level)))
        .init();
    tracing::info!("Tracing initialized");
    Ok(())
}
