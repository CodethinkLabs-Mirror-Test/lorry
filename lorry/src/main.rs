use mirrorlib::ensure_up_to_date;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = "https://github.com/rsc/diff.git".parse().unwrap();
    ensure_up_to_date(source).await.unwrap();
    Ok(())
}
