use tracing::{event, Level};

pub fn debug(msg: &str) {
    event!(Level::DEBUG, msg);
}

pub fn progress(msg: &str, verbose: bool) {
    debug(msg);
    if verbose {
        println!("{}", msg);
    }
}
