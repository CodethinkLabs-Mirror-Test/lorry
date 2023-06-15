use futures::StreamExt;
use futures::TryStreamExt;
use gitlab::api::AsyncQuery;

#[derive(Clone, Debug)]
pub struct GitLabDownstream {
    pub downstream_visibility: gitlab::api::common::VisibilityLevel,
    pub gitlab_instance: gitlab::AsyncGitlab,
}

impl GitLabDownstream {
    pub(crate) async fn prepare_repo(
        &self,
        repo_path: &str,
        metadata: super::super::upstream::UpstreamRepoMetadata,
    ) -> Result<(), Box<dyn std::error::Error>> {
        match gitlab::api::projects::Project::builder()
            .project(repo_path)
            .build()?
            .query_async(&self.gitlab_instance)
            .await
        {
            Ok(project) => {
                let project: &gitlab::types::Project = &project; // TODO this line exists to help the typechecker, bercayse I couldn't put the type in the Ok()
                tracing::info!("Project {repo_path} exists in local GitLab already.");

                //Update the description to match that from the upstream repo, if necessary
                if metadata.description != project.description && metadata.description.is_some() {
                    let new_description = metadata.description.unwrap(); //TODO don't like that I'm doing an is_some() -> unwrap. This might be clearer as a match
                    gitlab::api::projects::EditProject::builder()
                        .project(repo_path)
                        .description(new_description)
                        .build()? //TODO this `?` means that failing to build the query cfauses the function to exit; this is undesired, setting project description is noncritical!
                        .query_async(&self.gitlab_instance)
                        .await
                        // handle errors by reporting and continuing on; updating project description is not critical!
                        .map_or_else(
                            |e| {
                                tracing::debug!(
                                    "Failed to update description for {}: {e}",
                                    repo_path
                                )
                            },
                            |_: ()| (),
                        );
                }
                // Update the default branch to match that from the upstream repo
                //lorry 1 had a comment here:
                /*# This will fail if we haven't created the branch yet.
                # We'll fix it next time round. */
                //I'm not quite sure what it was referring to
                if metadata.head != project.default_branch && metadata.head.is_some() {
                    let new_head = metadata.head.unwrap(); //TODO: as above, this could be written as a match and might be more readable that way
                    gitlab::api::projects::EditProject::builder()
                        .project(repo_path)
                        .default_branch(new_head)
                        .build()?
                        .query_async(&self.gitlab_instance)
                        .await?; // updating the default branch *is* a critical failure so WE PASS THE ERROR UP
                }

                Ok(())
            }

            Err(_) => {
                let path_components = repo_path.split('/').collect::<Vec<_>>();

                if path_components.len() < 2 {
                    return Err(Box::new(PrepareRepoError::ProjectPathTooShort)
                        as Box<dyn std::error::Error>);
                }

                let namespace_id = self.create_parent_groups(&path_components).await?;
                let created_project: gitlab::Project = {
                    let mut b = gitlab::api::projects::CreateProject::builder();
                    b.name(*(path_components.last().unwrap()))
                        .visibility(self.downstream_visibility)
                        .namespace_id(namespace_id.value());

                    metadata.head.map(|head| b.default_branch(head)); //TODO perhaps supply worker::DEFAULT_BRANCH_NAME if metadata.head is None?

                    metadata
                        .description
                        .map(|description| b.description(description));
                    b.pages_access_level(gitlab::api::projects::FeatureAccessLevelPublic::Disabled)
                        .container_registry_enabled(false)
                        .autoclose_referenced_issues(false)
                        .lfs_enabled(true)
                        .auto_devops_enabled(false);

                    b.build()?.query_async(&self.gitlab_instance).await
                }?;

                gitlab::api::projects::EditProject::builder()
                    .project(created_project.id.value())
                    .issues_access_level(gitlab::api::projects::FeatureAccessLevel::Disabled)
                    .merge_requests_access_level(
                        gitlab::api::projects::FeatureAccessLevel::Disabled,
                    )
                    .builds_access_level(gitlab::api::projects::FeatureAccessLevel::Disabled)
                    .wiki_access_level(gitlab::api::projects::FeatureAccessLevel::Disabled)
                    .snippets_access_level(gitlab::api::projects::FeatureAccessLevel::Disabled)
                    .build()?
                    .query_async(&self.gitlab_instance)
                    .await?;

                tracing::info!("Created {} project in local Gitlab.", repo_path);
                Ok(())
            }
        }
    }

    /// Go through the path components. For each path component, make sure that the respective group exists, to create the full group tree, in preperation for creating a project at the most deeply nested group
    async fn create_parent_groups(
        &self,
        path_components: &Vec<&str>,
    ) -> Result<gitlab::GroupId, Box<dyn std::error::Error>> {
        struct Group {
            full_path: String,
            id: gitlab::GroupId,
        }

        let r = futures::stream::iter(path_components[0..=(path_components.len() - 1)].into_iter())
            .map(|v| Ok::<_, Box<dyn std::error::Error>>(v))
            .try_fold(
                Group {
                    full_path: "".to_string(),
                    id: gitlab::GroupId::new(1),
                }, //These are dummy placeholder values that will be replaced in the first iteration of the fold.
                |parent_group: Group, &group_name| async move {
                    let group_path = if parent_group.full_path.is_empty() {
                        group_name.to_string()
                    } else {
                        format!("{}/{group_name}", parent_group.full_path)
                    };

                    let group: Group = match gitlab::api::groups::Group::builder()
                        .group(group_path.as_str())
                        .build()?
                        .query_async(&self.gitlab_instance)
                        .await
                    {
                        Ok::<gitlab::Group, _>(g) => Ok(Group {
                            full_path: g.full_path,
                            id: g.id,
                        }),
                        Err(e) => match e {
                            gitlab::api::ApiError::GitlabService {
                                status: http::status::StatusCode::NOT_FOUND,
                                data: _,
                            } => {
                                let r: gitlab::Group = {
                                    let mut b = gitlab::api::groups::CreateGroup::builder();
                                    b.name(group_name);
                                    b.path(&group_path);
                                    b.visibility(self.downstream_visibility);
                                    if !parent_group.full_path.is_empty() {
                                        b.parent_id(parent_group.id.value());
                                    }
                                    b.build()?.query_async(&self.gitlab_instance).await
                                }?;

                                Ok(Group {
                                    full_path: r.full_path,
                                    id: r.id,
                                })
                            }

                            e => Err(Box::new(e) as Box<dyn std::error::Error>), //TODO try to drop the explicit cast
                        },
                    }?;

                    Ok(group)
                },
            )
            .await?
            .id;

        Ok(r)
    }
}

#[derive(thiserror::Error, Debug)]
enum PrepareRepoError {
    #[error("Project path contains less than two components: This would attempt to create a project outside a group.")]
    ProjectPathTooShort,
}
