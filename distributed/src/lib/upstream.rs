//TODO this mess might be a good usecase for dyn Trait objects
//TODO I can't remember, did we want to remove this? Can't rmember if this just encapsulates some ancient legacy
//Yes it's issue #13
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(crate) enum UpstreamType {
    #[serde(alias = "gitlab")]
    GitLab,
}

impl From<String> for UpstreamType {
    fn from(value: String) -> Self {
        match value.as_str() {
            "gitlab" => UpstreamType::GitLab,
            _ => panic!("A bad host name got into the system: This is a programming error!"),
        }
    }
}

pub(crate) enum Upstream {
    Gitlab,
}

impl Upstream {
    pub fn get_host_type_params(&self) {
        match self {
            Upstream::Gitlab => todo!(),
        }
    }
    pub async fn list_repos(&self) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        match self {
            Upstream::Gitlab => todo!(),
        }
    }
    pub fn get_repo_url(&self, repo_path: &str) -> String {
        todo!()
    }

    pub async fn get_repo_metadata(
        &self,
        repo_path: &str,
    ) -> Result<UpstreamRepoMetadata, Box<dyn std::error::Error + Send>> {
        match self {
            Upstream::Gitlab => todo!(),
        }
    }
}

//TODO this was a string-indexed dict in the original so god knows if this type signature is correct
#[derive(Debug)]
pub struct UpstreamRepoMetadata {
    pub head: Option<String>,
    pub description: Option<String>,
}

//TODO fold Upstream and UpstreamType together somehow
