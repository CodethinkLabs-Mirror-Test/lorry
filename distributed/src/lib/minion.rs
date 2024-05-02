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
