use std::io::Error;
use std::time::Duration;

pub struct Credentials {
    pub url: String,
    pub token: String,
    pub ssh_port: u16,
}

// Construct a temporary Gitlab instance with Docker for testing
pub struct Gitlab {
    timeout: Duration,
}

impl Gitlab {
    pub fn new() -> Self {
        Gitlab {
            timeout: Duration::from_secs(600),
        }
    }

    /// Specify the maximum amount of time it can take Gitlab to startup
    pub fn with_timeout(&mut self, seconds: u64) {
        self.timeout = Duration::from_secs(seconds);
    }
    /// Setup Gitlab and block until it is running and an access key has been
    /// configured.
    pub fn setup(&mut self) -> Result<Credentials, Error> {
        // poll for instance to be ready and credentials
        // perform any needed initialization here
        todo!("Implement me!");
    }
    /// Tear down the underlying Gitlab instance
    pub fn teardown(&mut self) -> Result<Credentials, Error> {
        todo!("Implement me!");
    }
}
