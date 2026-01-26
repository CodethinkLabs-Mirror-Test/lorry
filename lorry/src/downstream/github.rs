use octocrab::{models::Repository, Octocrab};
use serde::Serialize;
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
enum RepoPath<'a> {
    User(&'a str),
    Organisation { org: &'a str, name: &'a str },
}
impl RepoPath<'_> {
    fn repo_name(&self) -> &str {
        match self {
            RepoPath::User(name) => name,
            RepoPath::Organisation { org: _, name } => name,
        }
    }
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
        let components = repo_path.components();
        let path_components = components;
        let target_path = if path_components.len() != 2 {
            return Err(PrepareRepoError::InvalidPath(repo_path.clone()));
        } else if path_components[0] == self.user_name {
            RepoPath::User(path_components[1])
        } else {
            RepoPath::Organisation {
                org: path_components[0],
                name: path_components[1],
            }
        };

        let github_instance = self.get_current_client().await?;

        let existing_repo = self.get_repo(&target_path, &github_instance).await;
        match existing_repo {
            Ok(project) => {
                tracing::debug!("Project {repo_path} exists in GitHub already.");
                //Update the description to match that from the upstream repo, if necessary
                if metadata.description != project.description {
                    self.set_description(&target_path, &metadata, &github_instance)
                        .await?;
                }

                Ok(())
            }

            Err(e) => {
                tracing::info!("Need to create {repo_path} on GitHub due to err: {e:?}");
                // TODO is there a max length to a repo name on GitHub?
                self.create_project(&target_path, metadata, &github_instance)
                    .await?;

                tracing::info!("Created {} project in GitHub.", repo_path);

                Ok(())
            }
        }
    }

    async fn get_current_client(&self) -> Result<Octocrab, PrepareRepoError> {
        let token = self
            .token_source
            .clone()
            .extract_async()
            .await
            .map_err(PrepareRepoError::TokenFileCouldNotBeRead)?;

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
        target: &RepoPath<'_>,
        metadata: downstream::RepoMetadata,
        github_instance: &Octocrab,
    ) -> Result<(), PrepareRepoError> {
        #[derive(Debug, Serialize)]
        struct CreationRequestBody<'a> {
            name: &'a str,
            description: Option<&'a String>,
            homepage: Option<Url>,
            private: Option<bool>,
            team_id: Option<u64>,
            has_issues: Option<bool>,
        }

        match self.get_repo(target, github_instance).await {
            Ok(_) => Ok(()),
            Err(octocrab::Error::GitHub {
                source,
                backtrace: _,
            }) if source.status_code == reqwest::StatusCode::NOT_FOUND => {
                let body = CreationRequestBody {
                    name: target.repo_name(),
                    description: metadata.description.as_ref(),
                    homepage: None,
                    private: self.private_downstream,
                    team_id: None, // We assume noone wants to restrict access to the mirror beyond the orgs privacy
                    has_issues: Some(false),
                };
                match target {
                    RepoPath::User(_) => {
                        // https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#create-a-repository-for-the-authenticated-user
                        // TODO turn into an extension method (https://docs.rs/octocrab/0.48.1/octocrab/#http-api)
                        github_instance
                            .post::<_, std::collections::HashMap<(), ()>>(
                                "/user/repos",
                                Some(&body),
                            )
                            .await
                            .map_err(PrepareRepoError::CreateRepo)?;
                    }
                    RepoPath::Organisation { org, name: _ } => {
                        // TODO https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#create-an-organization-repository
                        // TODO turn into an extension method (https://docs.rs/octocrab/0.48.1/octocrab/#http-api)
                        github_instance
                            .post::<_, std::collections::HashMap<String, String>>(
                                format!("/orgs/{}/repos", org),
                                Some(&body),
                            )
                            .await
                            .map_err(PrepareRepoError::CreateRepo)?;
                    }
                };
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
        target: &RepoPath<'_>,
        metadata: &downstream::RepoMetadata,
        github_instance: &Octocrab,
    ) -> Result<(), PrepareRepoError> {
        if let Some(new_description) = &metadata.description {
            // To do this we need "Administration" repository permissions (write)
            let body = EditRequestBody {
                description: Some(new_description),
                default_branch: None,
            };
            edit_repo_request(
                self.owner(target),
                target.repo_name(),
                github_instance,
                body,
            )
            .await
            .map_err(PrepareRepoError::UpdateDescription)
        } else {
            Ok(())
        }
    }

    async fn get_repo(
        &self,
        target_path: &RepoPath<'_>,
        github_instance: &Octocrab,
    ) -> Result<Repository, octocrab::Error> {
        github_instance
            .repos(self.owner(target_path), target_path.repo_name())
            .get()
            .await
    }

    fn owner<'a>(&'a self, target_path: &'a RepoPath<'_>) -> &'a str {
        match target_path {
            RepoPath::User(_repo_name) => &self.user_name,
            RepoPath::Organisation { org, name: _name } => org,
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
