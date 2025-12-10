use octocrab::Octocrab;
use serde::Serialize;
use tokio::fs;
use url::Url;

use crate::{comms::LorryPath, config::TokenSource, downstream};

pub const BASE_URL: &str = "github.com";

/// Information about the downstream GitHub acces
#[derive(Clone, Debug)]
pub struct GitHubDownstream {
    // Indicates a request for a private repo. None means to let the forge choose.
    pub private_downstream: Option<bool>,
    // TODO need to validate that this would be accepted by Gitlab
    pub user_name: String,
    pub token_source: TokenSource,
}

/// Errors that can arise when trying to prepare a downstream GitHub repo
#[derive(thiserror::Error, Debug)]
pub(crate) enum PrepareRepoError {
    #[error("Repo path `{0}` is not valid for GitHub")]
    InvalidPath(LorryPath),
    #[error("Failed to create the mirror repository on GitHub: {0:?}")]
    CreateRepo(octocrab::Error),
    #[error("Failed to update the repository's description: {0:?}")]
    UpdateDescription(octocrab::Error),
    #[error("Could not read token file: {0}")]
    TokenFileCouldNotBeRead(#[from] std::io::Error),
    #[error("Failed to connect to the GitHub client: {0:?}")]
    BuildClient(octocrab::Error),
    #[error("Cannot find or create the mirror repository: {0:?}")]
    FindRepo(octocrab::Error),
}

impl GitHubDownstream {
    /// Setup up downstream GitHub repos into which upstream Git repos and raw
    /// files can be mirrored
    #[tracing::instrument(parent = None, skip_all)]
    pub(crate) async fn prepare_repo(
        &self,
        repo_path: &LorryPath,
        metadata: downstream::RepoMetadata,
    ) -> Result<(), PrepareRepoError> {
        let repo_name = if repo_path.components().len() != 2 {
            return Err(PrepareRepoError::InvalidPath(repo_path.clone()));
        } else if repo_path.components()[0] != self.user_name {
            return Err(PrepareRepoError::InvalidPath(repo_path.clone()));
        } else {
            repo_path.components()[1]
        };

        let github_instance = self.get_current_client().await?;

        let owner = &self.user_name;

        let existing_repo = github_instance.repos(owner, repo_name).get().await;

        match existing_repo {
            Ok(project) => {
                tracing::debug!("Project {repo_path} exists in GitHub already.");
                //Update the description to match that from the upstream repo, if necessary
                if metadata.description != project.description {
                    self.set_description(owner, repo_path, &metadata, &github_instance)
                        .await?;
                }

                Ok(())
            }

            Err(e) => {
                tracing::info!("Need to create {repo_path} on GitHub due to err: {e:?}");
                // TODO is there a max length to a repo name on GitHub?
                self.create_project(repo_name, owner, metadata, &github_instance)
                    .await?;

                tracing::info!("Created {} project in GitHub.", repo_path);

                Ok(())
            }
        }
    }

    async fn get_current_client(&self) -> Result<Octocrab, PrepareRepoError> {
        // TODO the same logic exists in gitlab.rs it should probably be a method on TokenSource.
        let token = match &self.token_source {
            TokenSource::Token(t) => t.to_owned(),
            TokenSource::File(p) => fs::read_to_string(p)
                .await
                .map_err(PrepareRepoError::TokenFileCouldNotBeRead)?
                .trim()
                .to_string(),
        };

        // TODO timeouts and retry can be set up here, with the correct crate features
        Octocrab::builder()
            .personal_token(token)
            .add_header(reqwest::header::ACCEPT, "application/json".to_string())
            .build()
            .map_err(PrepareRepoError::BuildClient)
    }

    /// Make sure the project exists. if it does not, we create it.
    async fn create_project(
        &self,
        repo_name: &str,
        owner: &str,
        metadata: downstream::RepoMetadata,
        github_instance: &Octocrab,
    ) -> Result<(), PrepareRepoError> {
        match github_instance.repos(owner, repo_name).get().await {
            Ok(_) => Ok(()),
            Err(octocrab::Error::GitHub {
                source,
                backtrace: _,
            }) if source.status_code == reqwest::StatusCode::NOT_FOUND => {
                #[derive(Debug, Serialize)]
                struct CreationRequestBody<'a> {
                    name: &'a str,
                    description: Option<&'a String>,
                    homepage: Option<Url>,
                    private: Option<bool>,
                    team_id: Option<u64>,
                    has_issues: Option<bool>,
                }

                let body = CreationRequestBody {
                    name: repo_name,
                    description: metadata.description.as_ref(),
                    homepage: None,
                    private: self.private_downstream,
                    team_id: None,
                    has_issues: Some(false),
                };

                // https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#create-a-repository-for-the-authenticated-user
                // TODO turn into an extension method (https://docs.rs/octocrab/0.48.1/octocrab/#http-api)
                github_instance
                    .post::<_, std::collections::HashMap<(), ()>>("/user/repos", Some(&body))
                    .await
                    .map_err(PrepareRepoError::CreateRepo)?;

                // TODO: GitLab backend disables some features: pages
                //  access, containers, autoclosing referenced issues,
                //  "auto-devops", making MRs,  the wiki feature, "builds",
                //  "snippets" (Gists?)
                Ok(())
            }

            Err(e) => {
                // request failed for reasons other than the repo not yet existing. We cannot recover from this.
                Err(PrepareRepoError::FindRepo(e))
            }
        }
    }

    /// Edit project description to match upstream repo
    async fn set_description(
        &self,
        owner: &str,
        repo_path: &str,
        metadata: &downstream::RepoMetadata,
        github_instance: &Octocrab,
    ) -> Result<(), PrepareRepoError> {
        if let Some(new_description) = &metadata.description {
            // To do this we need "Administration" repository permissions (write)
            let body = EditRequestBody {
                description: Some(new_description),
                default_branch: None,
            };
            edit_repo_request(owner, repo_path, github_instance, body)
                .await
                .map_err(PrepareRepoError::UpdateDescription)
        } else {
            Ok(())
        }
    }
}

async fn edit_repo_request(
    owner: &str,
    repo_path: &str,
    github_instance: &Octocrab,
    body: EditRequestBody<'_>,
) -> Result<(), octocrab::Error> {
    // TODO we may be able to get `owner` from `github_instance`

    // To do this we need "Administration" repository permissions (write)
    // https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#update-a-repository
    // TODO turn into an extension method
    github_instance
        .patch(format!("/repos/{owner}/{repo_path}"), Some(&body))
        .await
}

#[derive(Debug, Serialize)]
struct EditRequestBody<'a> {
    description: Option<&'a String>,
    default_branch: Option<&'a str>,
}
