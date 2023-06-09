use sqlx::migrate::MigrateDatabase;

#[tokio::main]
async fn main() {
    println!("cargo:rerun-if-changed=migrations");
    // This is so that when builds happen things work properly. It's not
    // ideal.
    let full_db_path = std::fs::canonicalize("..")
        .unwrap()
        .join("lorries.db")
        .display()
        .to_string();
    let db_url = format!("sqlite://{full_db_path}");
    println!("cargo:rustc-env=DATABASE_URL={db_url}");
    if !sqlx::Sqlite::database_exists(&db_url).await.unwrap() {
        sqlx::Sqlite::create_database(&db_url).await.unwrap();
    }
    let conn = sqlx::SqlitePool::connect(&db_url).await.unwrap();
    sqlx::migrate!().run(&conn).await.unwrap();
}
