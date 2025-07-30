use git2::Repository;
use rustc_version::version;

fn main() {
    if let Ok(lorry_repo) = Repository::open("..") {
        let commit_sha = lorry_repo
            .head()
            .expect("Could not get HEAD ref")
            .resolve()
            .expect("Could not resolve the HEAD ref")
            .target()
            .expect("Could not get OID of the HEAD ref");
        println!("cargo::rustc-env=LORRY_COMMIT={commit_sha}");
    }
    let toolchain_version = version()
        .expect("Could not get the toolchain version")
        .to_string();
    println!("cargo::rustc-env=LORRY_TOOLCHAIN_VERSION={toolchain_version}",);
}
