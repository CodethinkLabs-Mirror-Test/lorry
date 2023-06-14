//TODO the way this is implemnted, it might make more sense to use a Trait Object instead of an enum?

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum DownstreamType {
    Gerrit,
    Gitea,
    GitLab,
    #[value(skip)]
    Local,
}

impl DownstreamType {
    pub(crate) fn get_downstream_host(
        &self,
        app_settings: &super::ControllerSettings,
    ) -> Downstream {
        match self {
            DownstreamType::Gerrit => todo!(),
            DownstreamType::Gitea => todo!(),
            DownstreamType::GitLab => Downstream::GitLab(todo!()),
            DownstreamType::Local => Downstream::Local(super::hosts::local::LocalDownstream {
                base_dir: app_settings.local_base_directory.clone(), //TODO try to avoid this clone!
            }),
        }
    }
}

pub(crate) enum Downstream {
    Gerrit,
    Gitea,
    GitLab(super::hosts::gitlab::GitLabDownstream),
    Local(super::hosts::local::LocalDownstream),
}

impl Downstream {
    pub async fn prepare_repo(
        &self,
        repo_path: &str,
        metadata: super::upstream::UpstreamRepoMetadata,
    ) -> Result<(), Box<dyn std::error::Error>> {
        match self {
            Downstream::Gerrit => todo!(),
            Downstream::Gitea => todo!(),
            Downstream::GitLab(g) => g.prepare_repo(repo_path, metadata).await,
            Downstream::Local(l) => l.prepare_repo(repo_path, metadata).await,
        }
    }
}
