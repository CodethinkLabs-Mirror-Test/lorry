use std::io::Error;
use std::path::PathBuf;

use clap::Parser;
use git_server::{Configuration, Server};
use tracing::Level;

/// Tiny git-server mostly for testing purposes, point it at a directory and
/// it will serve any repositories from within over HTTP.
#[derive(Parser)]
#[command(version, about, long_about = None)]
struct Cli {
    /// Address to listen for connections on
    #[arg(long)]
    address: Option<String>,
    /// Logging Level
    #[arg(long)]
    level: Option<Level>,
    /// Authentication string user:password
    #[arg(short, long)]
    auth: Option<String>,
    /// Add an artificial delay in the upstream response, format should be
    /// start:end where each value are number of seconds
    #[arg(short, long)]
    delay: Option<String>,
    /// Directory to serve git repositories from
    workdir: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let args = Cli::parse();
    tracing_subscriber::fmt()
        .compact()
        .with_line_number(true)
        .with_max_level(args.level.unwrap_or(Level::INFO))
        .init();
    let mut config = Configuration::default();
    if let Some(address) = args.address {
        config.address = address.clone()
    }
    if let Some(workdir) = args.workdir {
        config.root = workdir.clone()
    }
    if let Some(auth) = args.auth {
        let split: Vec<&str> = auth.splitn(2, ':').collect();
        let username = split.first().unwrap().to_string();
        let password = split.get(1).unwrap().to_string();
        config.auth = Some((username.to_string(), password.to_string()));
    }
    if let Some(delay) = args.delay {
        let split: Vec<&str> = delay.splitn(2, ':').collect();
        let start = split.first().unwrap().to_string();
        let start: u64 = start.parse().unwrap();
        let end = split.get(1).unwrap().to_string();
        let end: u64 = end.parse().unwrap();
        config.delay = Some((start, end));
    }
    tracing::info!("Serving repositories from {:?}", config.root);
    tracing::info!("Listening @ {}", config.address);
    let listener = tokio::net::TcpListener::bind(config.address.clone())
        .await
        .unwrap();
    Server(config).serve(listener).await?;
    Ok(())
}
