use anyhow::Result;
use git2::Repository;
use rustc_version::version;

fn main() -> Result<()> {
    if let Ok(lorry_repo) = Repository::open("..") {
        let commit_sha = lorry_repo.head()?.resolve()?.target().unwrap();
        println!("cargo::rustc-env=LORRY_COMMIT={}", commit_sha);
    }
    let toolchain_version = version()?.to_string();
    println!(
        "cargo::rustc-env=LORRY_TOOLCHAIN_VERSION={}",
        toolchain_version
    );
    Ok(())
}
