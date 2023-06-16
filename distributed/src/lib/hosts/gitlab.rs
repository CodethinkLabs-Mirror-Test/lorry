use futures::StreamExt;
use futures::TryStreamExt;
use gitlab::api::AsyncQuery;

#[derive(Clone, Debug)]
pub struct GitLabDownstream {
    pub downstream_visibility: gitlab::api::common::VisibilityLevel,
    pub gitlab_instance: gitlab::AsyncGitlab,
}

impl GitLabDownstream {
    #[tracing::instrument]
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

                if project.default_branch.is_some() {
                    if metadata.head != project.default_branch && metadata.head.is_some() {
                        let new_head = metadata.head.unwrap();
                        //create the branch in casde it does not already exist
                        let _: Option<()> =
                            gitlab::api::projects::repository::branches::CreateBranch::builder()
                                .project(repo_path)
                                .branch(&new_head)
                                .build()?
                                .query_async(&self.gitlab_instance)
                                .await
                                .ok(); //it's OK to fail this, that would just mean the branch already exists; that or networkk issues which shouldn't be a crashing issue. Plus a this could be updated by the incoming pull. PLUS it's just the default branch, not actual content
                                       //TODO: as above, this could be written as a match and might be more readable that way
                                       //it's fine to fail this call; if we failed, it's probably because the branch doesn't exist, but that should be fine, we'll get the branch when we pull anyway!
                        let _: Option<()> = gitlab::api::projects::EditProject::builder()
                            .project(repo_path)
                            .default_branch(new_head)
                            .build()?
                            .query_async(&self.gitlab_instance)
                            .await
                            .ok();
                        Ok(())
                    } else {
                        // Either the downstream and upstream defrault brnaches agree, which is good, we don't need to do anything
                        // Or, the upstream default branch is not set. I have no idea what would cause that but I guess we'll just chug along anyway
                        //TODO seriously what would that case mean? Is it even possible?
                        Ok(())
                    }
                } else {
                    //the downstream has no default branch. That's OK, that should just mean we haven't pulled from upstream yet. Once we do that we'll get a default branch.
                    // So we return OK on the basis that we're about to pull to the downstream, which will shouldn't be obstructed by this fact, and will fix it
                    Ok(())
                }
            }

            Err(e) => {
                tracing::info!("Need to create {repo_path} on local GitLab due to err: {e}");
                let path_components = repo_path.split('/').collect::<Vec<_>>();

                if path_components.len() < 2 {
                    return Err(Box::new(PrepareRepoError::ProjectPathTooShort)
                        as Box<dyn std::error::Error>);
                }

                let namespace_id = self.create_parent_groups(&path_components).await?;
                let created_project: gitlab::Project = {
                    let existing_project: Result<gitlab::Project, _> =
                        gitlab::api::projects::Project::builder()
                            .project(repo_path)
                            .build()?
                            .query_async(&self.gitlab_instance)
                            .await;
                    match existing_project {
                        Ok(ex) => Ok(ex),
                        Err(_) => {
                            let mut b = gitlab::api::projects::CreateProject::builder();
                            b.name(*(path_components.last().unwrap()))
                                .visibility(self.downstream_visibility)
                                .namespace_id(namespace_id.value());
                            b.path(*(path_components.last().unwrap()));

                            //TODO perhaps supply worker::DEFAULT_BRANCH_NAME if metadata.head is None? But that would not line up with the upstream...
                            //TODO we need to create a branch befor we set it as default!

                            match metadata.head {
                                Some(head) => {
                                    //create the branch before we set it as default, or we'll get an error
                                    let _: Option<()> =
                                gitlab::api::projects::repository::branches::CreateBranch::builder()
                                    .project(repo_path)
                                    .branch(&head)
                                    .build()?
                                    .query_async(&self.gitlab_instance)
                                    .await
                                    .ok();
                                    b.default_branch(head);
                                }
                                None => (),
                            };

                            metadata
                                .description
                                .map(|description| b.description(description));
                            b.pages_access_level(
                                gitlab::api::projects::FeatureAccessLevelPublic::Disabled,
                            )
                            .container_registry_enabled(false)
                            .autoclose_referenced_issues(false)
                            .lfs_enabled(true)
                            .auto_devops_enabled(false);

                            b.build()?.query_async(&self.gitlab_instance).await
                        }
                    }
                }?;

                tracing::info!("Created {} project in local Gitlab.", repo_path);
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

                tracing::info!("Set up fully {} project in local Gitlab.", repo_path);
                Ok(())
            }
        }
    }

    /// Go through the path components. For each path component, make sure that the respective group exists, to create the full group tree, in preperation for creating a project at the most deeply nested group
    //TODO during verification testing this DOES NOT WORK, I keep getting 403s trying to create them. But it should work fine if you manually create the groups first?
    #[tracing::instrument]
    async fn create_parent_groups(
        &self,
        path_components: &Vec<&str>,
    ) -> Result<gitlab::GroupId, Box<dyn std::error::Error>> {
        struct Group {
            full_path: String,
            id: gitlab::GroupId,
        }

        let r = futures::stream::iter(path_components[0..(path_components.len() - 1)].into_iter())
            .map(|v| Ok::<_, Box<dyn std::error::Error>>(v))
            .try_fold(
                Group {
                    full_path: "".to_string(),
                    id: gitlab::GroupId::new(0),
                }, //These are dummy placeholder values that will be replaced in the first iteration of the fold.
                //TODO THIS IS STILL A GUARD VALUE THOUGH FIX IT UP TO BE CLEARER
                |parent_group: Group, &group_name| async move {
                    let group_path = if parent_group.full_path.is_empty() {
                        group_name.to_string()
                    } else {
                        format!("{}/{group_name}", parent_group.full_path)
                    };

                    tracing::debug!("Creating group {group_path} if necessary");

                    let group: Group = match gitlab::api::groups::Group::builder()
                        .group(group_path.as_str())
                        .build()?
                        .query_async(&self.gitlab_instance)
                        .await
                    {
                        Ok::<gitlab::Group, _>(g) => {
                            tracing::debug!("Group {} was found!", &g.full_path);
                            Ok(Group {
                                full_path: g.full_path,
                                id: g.id,
                            })
                        }

                        Err(e) => match e {
                            // TODO I am really unsure about this. I used to check for ApiError::GitlabService, but that was failing in testing
                            // Looking at the docs, it seems we can get the "group not found" message in several different enum variants
                            // i.e GitLabService allowed me to specify an error code!
                            // so in conclusion TODO Make sure that we cover all the possible ways Gitlab can tell us we need to create this group
                            gitlab::api::ApiError::Gitlab { msg: _ } => {
                                tracing::debug!("trying to create group {group_path}...");
                                let r: gitlab::Group = {
                                    let mut b = gitlab::api::groups::CreateGroup::builder();
                                    b.name(group_name);
                                    b.path(group_name);
                                    if !parent_group.full_path.is_empty() {
                                        b.parent_id(parent_group.id.value()); //There is a real parent group so make the new group a subgroup of it
                                    }
                                    b.visibility(self.downstream_visibility);

                                    b.build()?.query_async(&self.gitlab_instance).await
                                }?;

                                Ok(Group {
                                    full_path: r.full_path,
                                    id: r.id,
                                })
                            }

                            e => {
                                tracing::debug!(
                                    "Got some other critical error:{e}. Debug form: {:?}",
                                    e
                                );
                                Err(Box::new(e) as Box<dyn std::error::Error>)
                            } //TODO try to drop the explicit cast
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
