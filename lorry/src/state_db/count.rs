use super::*;
// 1050

impl StateDatabase {
    #[tracing::instrument(skip_all)]
    pub async fn count_lorries(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM lorries")
            .fetch_one(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
            .map(|r| r.count)
    }

    #[tracing::instrument(skip_all)]
    pub async fn count_failing_lorries(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM lorries WHERE last_run_exit != 0")
            .fetch_one(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
            .map(|r| r.count)
    }

    #[tracing::instrument(skip_all)]
    pub async fn count_successful_lorries(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM lorries WHERE last_run_exit == 0")
            .fetch_one(&self.0)
            .await
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
            .map(|r| r.count)
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn count_job_records(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM jobs")
            .fetch_one(&self.0)
            .await
            .map(|r| r.count)
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn count_failing_jobs(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!("SELECT COUNT(*) AS count FROM jobs WHERE exit != 0 OR status != 'Successful'")
            .fetch_one(&self.0)
            .await
            .map(|r| r.count)
            .map_err(|e| {
                tracing::error!("DB operation failed:{}", e);
                e
            })
    }

    #[tracing::instrument(skip_all)]
    pub(crate) async fn count_successful_jobs(&self) -> Result<i32, sqlx::Error> {
        sqlx::query!(
            "SELECT COUNT(*) AS count FROM jobs WHERE exit == 0 AND status == 'Successful'"
        )
        .fetch_one(&self.0)
        .await
        .map(|r| r.count)
        .map_err(|e| {
            tracing::error!("DB operation failed:{}", e);
            e
        })
    }
}
