//TODO the way this is implemnted, it might make more sense to use a Trait Object instead of an enum?

use crate::comms;
use crate::upstream;

#[derive(Clone, Debug)]
pub enum Downstream {
    Gerrit,
    Gitea,
    GitLab(super::hosts::gitlab::GitLabDownstream),
    Local(super::hosts::local::LocalDownstream),
}

impl Downstream {
    pub async fn prepare_repo(
        &self,
        repo_path: &comms::LorryPath,
        metadata: upstream::UpstreamRepoMetadata,
    ) -> Result<(), Box<dyn std::error::Error + Send>> {
        match self {
            Downstream::Gerrit => todo!(),
            Downstream::Gitea => todo!(),
            Downstream::GitLab(g) => g.prepare_repo(repo_path, metadata).await,
            Downstream::Local(l) => l.prepare_repo(repo_path, metadata).await,
        }
    }
}

#[derive(clap::Subcommand, Debug)]
pub enum DownstreamSetup {
    #[command(skip)]
    Local {
        #[arg(long = "base_directory")]
        base_dir: std::path::PathBuf,
    },
    /// Use a downstream git server running GitLab
    #[command(name = "gitlab")]
    Gitlab {
        /// The base URL of the server. 
        /// If you would like to mirror only within a certain subgroup, make sure to include the path to that group in the URL.
        /// Please do not include a scheme identifier.
        #[arg(long = "host-url")]
        host_url: String, //making this into a Url means we have to give http://, and that breaks the GitLab API.

        /// Visibility setting for the created repositories
        #[arg(long = "visibility", value_enum)]
        downstream_visibility: Visibility,

        /// Private access token to use for access to the GitLab API. Make sure that this has full access to the server you are mirroring to!
        #[arg(long = "gitlab-private-token")]
        private_token: String,
    },
}

#[derive(clap::ValueEnum, Copy, Clone, Debug)]
pub enum Visibility {
    Public,
    Internal,
    Private,
}

#[async_convert::async_trait]
impl async_convert::TryFrom<DownstreamSetup> for Downstream {
    type Error = gitlab::GitlabError;

    async fn try_from(value: DownstreamSetup) -> Result<Self, Self::Error> {
        match value {
            DownstreamSetup::Local { base_dir } => {
                Ok(Downstream::Local(super::hosts::local::LocalDownstream {
                    base_dir: base_dir,
                }))
            }
            DownstreamSetup::Gitlab {
                host_url,
                downstream_visibility,
                private_token,
            } => Ok(Downstream::GitLab(super::hosts::gitlab::GitLabDownstream {
                downstream_visibility: downstream_visibility.into(),
                gitlab_instance: gitlab::GitlabBuilder::new(host_url, private_token)
                    .build_async()
                    .await?,
            })),
        }
    }
}

impl From<Visibility> for gitlab::api::common::VisibilityLevel {
    fn from(value: Visibility) -> Self {
        match value {
            Visibility::Public => gitlab::api::common::VisibilityLevel::Public,
            Visibility::Internal => gitlab::api::common::VisibilityLevel::Internal,
            Visibility::Private => gitlab::api::common::VisibilityLevel::Private,
        }
    }
}
