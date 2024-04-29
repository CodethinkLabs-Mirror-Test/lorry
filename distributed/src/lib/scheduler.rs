use std::sync::Arc;

use tokio::runtime::Builder;

use crate::read_config;
use crate::ControllerSettings;
use crate::StateDatabase;

pub async fn run_all(db_url: &str, app_settings: &ControllerSettings) {
    let pool = StateDatabase::connect(db_url, false).await.unwrap();
    let pool = Arc::new(pool);
    let handle = Builder::new_current_thread()
        .thread_name("lorry-config-reader")
        .build()
        .unwrap();
    let settings = app_settings.clone();
    let handle = handle.spawn(async move {
        let db = pool.clone();
        let settings = settings.clone();
        read_config::periodic(db, &settings).await
    });
    let _ = handle.await;
}
