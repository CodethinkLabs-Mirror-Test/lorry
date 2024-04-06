use std::str::FromStr;

use thiserror::Error;
use tonic::{transport::Error as TonicError, Status};
use url::{ParseError, Url};

pub mod gitlab {
    use tonic::include_proto;
    include_proto!("gitaly");
}

#[derive(Error, Debug)]
pub enum MirrorError {
    #[error("tonic rpc error")]
    Tonic(#[from] TonicError),
    // FIXME
    #[error("tonic non 200 status")]
    TonicStatus(#[from] Status),
}

/// Source represents a remote source code repository
#[derive(Debug, Clone)]
pub struct Source {
    pub url: Url,
    raw: String,
}

impl FromStr for Source {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let raw = s.to_string();
        let url: Url = s.parse()?;
        Ok(Source { url, raw })
    }
}

/// Ensure that the repository is up to date
pub async fn ensure_up_to_date(source: Source) -> Result<(), MirrorError> {
    let mut client = gitlab::repository_service_client::RepositoryServiceClient::connect(
        "http://127.0.0.1:8075",
    )
    .await?;
    println!("CALLING");
    /*
    let response = client
        .repository_exists(gitlab::RepositoryExistsRequest {
            repository: Some(gitlab::Repository {
                storage_name: String::from("default"),
                relative_path: String::from("@hashed/6b/86/6b86b273ff34fce19d6b804eff5a3f5747ada4eaa22f1d49c01e52ddb7875b4b.git"),
                // gl_repository: "root/test1".to_string(),
                gl_project_path: "root".to_string(),
                ..Default::default()
            }),
        })
        .await?;
    */
    let response = client
        .create_repository_from_url(gitlab::CreateRepositoryFromUrlRequest {
            repository: Some(gitlab::Repository {
                storage_name: String::from("default"),
                relative_path: String::from("fixme"),
                gl_project_path: String::from("root/fuu"),
                ..Default::default()
            }),
            url: String::from("https://github.com/rsc/diff.git"),
            http_authorization_header: String::new(),
            mirror: true,
            resolved_address: String::new(),
        })
        .await?;
    println!("GOT RESPONSE: {:?}", response);
    Ok(())
}
