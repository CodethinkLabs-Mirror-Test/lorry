use octocrab::{models::Repository, Octocrab};
use serde::Serialize;
use url::Url;

use crate::{comms::LorryPath, config::TokenSource, downstream};

pub const BASE_URL: &str = "github.com";

/// Information about the downstream GitHub access
#[derive(Clone, Debug)]
pub struct GitHubDownstream {
    // Indicates a request for a private repo. None means to let the forge choose.
    pub private_downstream: Option<bool>,
    pub auth: GitHubAuthSource,
}

#[derive(Clone, Debug)]
pub enum GitHubAuthSource {
    Token(TokenSource),
    App {
        app_id: u64,
        private_key: jsonwebtoken::EncodingKey, // TODO probably shouldn't be exposing a library type
    },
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
    #[error("Could not find the {0} namespace.")]
    MissingNamespace(String),
    #[error("{namespace} is not a valid user or organisation, claims to be a {type}")]
    UnknownNamespaceType { namespace: String, r#type: String },
    #[error("GitHub went away while authenticating as an app: {0:?}")]
    GitHubUnreachable(octocrab::Error),
}
enum RepoPath<'a> {
    User { user: &'a str, name: &'a str },
    Organisation { org: &'a str, name: &'a str },
}
impl RepoPath<'_> {
    fn repo_name(&self) -> &str {
        match self {
            RepoPath::User { user: _, name } => name,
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
        let (github_instance, target_path) = create_client(&self.auth, repo_path).await?;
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
                    RepoPath::User { user: _, name: _ } => {
                        // https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#create-a-repository-for-the-authenticated-user
                        // TODO turn into an extension method (https://docs.rs/octocrab/0.48.1/octocrab/#http-api)
                        github_instance
                            .post::<_, std::collections::HashMap<String, String>>(
                                "/user/repos",
                                Some(&body),
                            )
                            .await
                            .map_err(PrepareRepoError::CreateRepo)?;
                    }
                    RepoPath::Organisation { org, name: _ } => {
                        // https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#create-an-organization-repository
                        // TODO turn into an extension method
                        // (https://docs.rs/octocrab/0.48.1/octocrab/#http-api)
                        //
                        // Dropping into lower-level methods (`__post` instead
                        // of `post`) because octocrab tries to parse the
                        // response body in `__post`, even thought we don't use
                        // it, and then chokes because we don't supply the
                        // response schema, and doesn't know it itself.
                        {
                            async move {
                                let response = github_instance
                                    ._post(format!("/orgs/{}/repos", org), Some(&body))
                                    .await;
                                match response {
                                    Ok(t) => octocrab::map_github_error(t).await,
                                    Err(e) => Err(e),
                                }
                            }
                        }
                        .await
                        .map_err(PrepareRepoError::CreateRepo)?; // TODO need to check response was positive. AAAAAAA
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
            RepoPath::User { user, name: _ } => user,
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

pub async fn get_token(
    auth: &GitHubAuthSource,
    work_path: &LorryPath,
    client: Option<&Octocrab>,
) -> Result<String, PrepareRepoError> {
    use secrecy::ExposeSecret;
    match auth {
        GitHubAuthSource::Token(token_source) => token_source
            .clone()
            .extract_async()
            .await
            .map_err(PrepareRepoError::TokenFileCouldNotBeRead),
        GitHubAuthSource::App { .. } => {
            let client = if let Some(c) = client {
                c
            } else {
                &create_client(auth, work_path).await?.0
            };

            client
                .installation_token()
                .await
                .map_err(PrepareRepoError::BuildClient)
                .map(|s| s.expose_secret().to_owned())
        }
    }
}

#[tracing::instrument(parent = None, skip_all)]
async fn create_client<'a>(
    auth: &GitHubAuthSource,
    repo_path: &'a LorryPath,
) -> Result<(Octocrab, RepoPath<'a>), PrepareRepoError> {
    let components = repo_path.components();
    let path_components = components;
    let &[namespace, repo_name] = path_components.as_slice() else {
        return Err(PrepareRepoError::InvalidPath(repo_path.clone()));
    };

    let repo_path = |user_type| {
        if user_type == "User" {
            Ok(RepoPath::User {
                user: namespace,
                name: repo_name,
            })
        } else if user_type == "Organization" {
            Ok(RepoPath::Organisation {
                org: namespace,
                name: repo_name,
            })
        } else {
            Err(PrepareRepoError::UnknownNamespaceType {
                namespace: namespace.to_owned(),
                r#type: user_type,
            })
        }
    };

    match &auth {
        GitHubAuthSource::Token(token) => {
            let token = token
                .clone()
                .extract_async()
                .await
                .map_err(PrepareRepoError::TokenFileCouldNotBeRead)?;
            let github_instance = Octocrab::builder()
                .personal_token(token)
                .add_header(reqwest::header::ACCEPT, "application/json".to_string())
                .build()
                .map_err(PrepareRepoError::BuildClient)?;

            let user_type = github_instance
                .users(namespace)
                .profile()
                .await
                .map_err(|_| PrepareRepoError::MissingNamespace(namespace.to_owned()))?
                .r#type;

            Ok((github_instance, repo_path(user_type)?))
        }
        GitHubAuthSource::App {
            app_id,
            private_key,
        } => {
            // Authenticate as an app
            let app_client = Octocrab::builder()
                .app((*app_id).into(), dbg!(private_key).clone())
                .add_header(reqwest::header::ACCEPT, "application/json".to_string())
                .build()
                .map_err(PrepareRepoError::BuildClient)?;
            // Find the installation corresponding to the namespace we wish
            // to mirror into and authenticate as it
            let installation = app_client
                .apps()
                .installations()
                .send()
                .await
                .map_err(PrepareRepoError::GitHubUnreachable)?
                .into_iter()
                .find(|i| i.account.login == namespace)
                .ok_or_else(|| PrepareRepoError::MissingNamespace(namespace.to_owned()))?;

            Ok((
                app_client
                    .installation(installation.id)
                    .map_err(PrepareRepoError::BuildClient)?,
                repo_path(installation.account.r#type)?,
            ))
        }
    }
}
