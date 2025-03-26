//!
//! Used to retry functions with backoff. Currently implemented for remote
//! confgit connections.

use std::time::Duration;

use backoff::{backoff::Backoff, ExponentialBackoff};

#[derive(thiserror::Error, Debug)]
pub enum TimeoutError {
    #[error("Maximum time elapsed exceeded: {0} seconds")]
    MaxElapsedTimeExceeded(u64),
}
/// Run retry for various functions. Create an instance of backoff to record
/// time elapsed. If time elapsed exceeds maxmimum interval defined in config
/// panic and crash Lorry.
pub async fn run_backoff(backoff: &mut ExponentialBackoff) -> Result<(), TimeoutError> {
    tracing::warn!(
        "Connection failed : Time elapsed: {:?}",
        backoff.get_elapsed_time()
    );
    match backoff.next_backoff() {
        Some(time) => tokio::time::sleep(time).await,
        None => {
            return Err(TimeoutError::MaxElapsedTimeExceeded(Duration::as_secs(
                &backoff.max_elapsed_time.unwrap(),
            )))
        }
    }
    Ok(())
}

pub fn create_backoff(connection_timeout: Duration) -> ExponentialBackoff {
    ExponentialBackoff {
        max_elapsed_time: Some(connection_timeout),
        ..Default::default()
    }
}
#[cfg(test)]
mod test {
    use std::time::Duration;

    use backoff::ExponentialBackoff;

    use crate::backoff::run_backoff;

    #[tokio::test]
    #[should_panic]
    async fn test_backoff() {
        // create backoff instance to record elapsed time
        let mut backoff = ExponentialBackoff {
            max_elapsed_time: Some(Duration::from_secs(5)),
            ..Default::default()
        };
        // Retry read_config for the duration of time specified by timeout
        loop {
            run_backoff(&mut backoff).await.unwrap();
        }
    }
}
