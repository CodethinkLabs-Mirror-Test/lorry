use gitlab::api::Query;

#[derive(Clone, Debug)]
pub struct GitLabDownstream {
    pub downstream_visibility: gitlab::api::common::VisibilityLevel,
    pub gitlab_instance: gitlab::Gitlab, 
    //TODO try to move to AsyncGitLab type? it wasn't typechecking earlier but should be a better fit for our async.
    //I noted a .query_async function, perhaps we could swap out the calls fro .query to those and AsyncGitlab will work then
    //TODO file this as an issue when we merge this commit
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
            .query(&self.gitlab_instance)
        {
            Ok(project) => {
                let project: &gitlab::types::Project = &project; // TODO this line exists to help the typechecker, bercayse I couldn't put the type in the Ok()
                tracing::info!("Project {repo_path} exists in local GitLab already.");

                //Update the description to match that from the upstream repo, if necessary
                metadata
                    .description
                    .filter(|metadata_description| {
                        project
                            .description
                            .as_ref()
                            .map_or(true, |p_desc| p_desc != metadata_description)
                    })
                    .map(
                        |new_description| -> Result<(), Box<dyn std::error::Error>> {
                            Ok(gitlab::api::projects::EditProject::builder()
                                .project(repo_path)
                                .description(new_description)
                                .build()?
                                .query(&self.gitlab_instance)?)
                            //TODO how should we handle a failure on the part of build().query()?
                            //Would probably make sense just to log and move on; updating the description isn't *critical*
                        },
                    )
                    .unwrap_or(Ok(()))?;

                // Update the default branch to match that from the upstream repo
                //lorry 1 had a comment here:
                /*# This will fail if we haven't created the branch yet.
                # We'll fix it next time round. */
                //I'm not quite sure what it was referring to

                metadata
                    .head
                    .filter(|metadata_head| {
                        project
                            .default_branch
                            .as_ref()
                            .map_or(true, |p_head| p_head != metadata_head)
                    })
                    .map(|new_head| -> Result<(), Box<dyn std::error::Error>> {
                        Ok(gitlab::api::projects::EditProject::builder()
                            .project(repo_path)
                            .default_branch(new_head)
                            .build()?
                            .query(&self.gitlab_instance)?)
                    })
                    .unwrap_or(Ok(()))
            }

            Err(_) => {
                let path_components = repo_path.split('/').collect::<Vec<_>>();

                if path_components.len() < 2 {
                    return Err(Box::new(PrepareRepoError::ProjectPathTooShort)
                        as Box<dyn std::error::Error>);
                }

                let namespace_id = self.create_parent_groups(&path_components)?;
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

                    b.build()?.query(&self.gitlab_instance)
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
                    .query(&self.gitlab_instance)?;

                tracing::info!("Created {} project in local Gitlab.", repo_path);
                Ok(())
            }
        }
    }

    /// Go through the path components. For each path component, make sure that the respective group exists, to create the full group tree, in preperation for creating a project at the most deeply nested group
    fn create_parent_groups(
        &self,
        path_components: &Vec<&str>,
    ) -> Result<gitlab::GroupId, Box<dyn std::error::Error>> {
        struct Group {
            full_path: String,
            id: gitlab::GroupId,
        }

        let r = path_components[0..=(path_components.len() - 1)]
            .into_iter()
            .try_fold(
                Group {
                    full_path: "".to_string(),
                    id: gitlab::GroupId::new(1),
                }, //These are dummy placeholder values that will be replaced in the first iteration of the fold.
                |parent_group: Group, &group_name| -> Result<Group, Box<dyn std::error::Error>> {
                    let group_path = if parent_group.full_path.is_empty() {
                        group_name.to_string()
                    } else {
                        format!("{}/{group_name}", parent_group.full_path)
                    };

                    let group: Group = match gitlab::api::groups::Group::builder()
                        .group(group_path.as_str())
                        .build()?
                        .query(&self.gitlab_instance)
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
                                    b.build()?.query(&self.gitlab_instance)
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
            )?
            .id;

        Ok(r)
    }
}

#[derive(thiserror::Error, Debug)]
enum PrepareRepoError {
    #[error("Project path contains less than two components: This would attempt to create a project outside a group.")]
    ProjectPathTooShort,
}
