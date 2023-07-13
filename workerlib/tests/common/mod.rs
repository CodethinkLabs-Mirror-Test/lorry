use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

use tempfile::TempDir;
//cribbed from git-testament
pub fn prep_temp_folder(name: &str) -> TempDir {
    tempfile::Builder::new()
        .prefix(&format!("test-{name}-"))
        .tempdir_in(test_base_dir())
        .expect("Unable to create temporary directory for test")
}

pub fn test_base_dir() -> PathBuf {
    let mut base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    base.push("tests");
    base.push("lorry");
    std::fs::create_dir_all(&base).expect("Unable to create test base directory");
    base
}

pub(crate) fn get_all_relative_paths<P: AsRef<Path>>(p: P, top_level: bool) -> Vec<String> {
    let p = p.as_ref();
    let folder_name = p.file_name().unwrap().to_os_string().into_string().unwrap();

    let files = p
        .read_dir()
        .unwrap()
        .map(|r| r.unwrap().path())
        .filter(|f| f.is_file())
        .map(|n| n.file_name().unwrap().to_os_string().into_string().unwrap());
    //.collect::<Vec<_>>();

    let dirs = p
        .read_dir()
        .unwrap()
        .map(|r| r.unwrap().path())
        .filter(|f| f.is_dir());

    let f = dirs.flat_map(|d| get_all_relative_paths(d, false));
    //.collect::<Vec<_>>();

    if !top_level {
        f.chain(files)
            .map(|s| {
                //append the folder name to the filenames given

                format!("{}/{}", folder_name, s)
            })
            .collect()
    } else {
        f.chain(files).collect()
    }
}

pub fn write_to_file(f: &PathBuf, b: &[u8]) -> std::io::Result<()> {
    File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(f)
        .unwrap()
        .write_all(b)
}

pub fn create_upstream(bare: bool) -> TempDir {
    let upstream_dir: TempDir = prep_temp_folder("upstream");
    if !upstream_dir.path().exists() {
        std::fs::create_dir(&upstream_dir).unwrap();
    }

    run_cmd(
        upstream_dir.path(),
        "git",
        if !bare {
            &["init", "-b", workerlib::DEFAULT_BRANCH_NAME]
        } else {
            &["init", "--bare", "-b", workerlib::DEFAULT_BRANCH_NAME]
        },
    );
    upstream_dir
}

pub fn commit_changes<P: AsRef<Path>>(repo_dir: P) {
    run_cmd(repo_dir.as_ref(), "git", &["add", "*"]);
    run_cmd(
        repo_dir.as_ref(),
        "git",
        &["commit", "-a", "-m", "Commited file."],
    );
}

#[macro_export]
mod macros {
    #[macro_export]
    macro_rules! assert_repos_equal {
( $upstream_repo:expr,$downstream_repo:expr) => {
    let mut upstream_file_list = common::get_all_relative_paths($upstream_repo, true);
    let mut downstream_file_list = common::get_all_relative_paths($downstream_repo, true);
    //remove files under the `.git` directory

    let is_git_directory = |name: &str| -> bool { name.starts_with(".git/") };

    //don't read the update count file, it will never be equal and is irrelvant to directory equality for our uses

    let is_update_count_file = |name: &str| -> bool { name == "lorry-update-count" };
    upstream_file_list = upstream_file_list
        .into_iter()
        .filter(|s| !is_git_directory(s))
        .filter(|s| !is_update_count_file(s))
        .collect();

    downstream_file_list = downstream_file_list
        .into_iter()
        .filter(|s| !is_git_directory(s))
        .filter(|s| !is_update_count_file(s))
        .collect();

    upstream_file_list.sort();
    downstream_file_list.sort();

    assert_eq!(upstream_file_list, downstream_file_list);

    //now to test every file's contents

    let file_pairs = upstream_file_list.iter().zip(downstream_file_list.iter());

    file_pairs
        .map(|(u, d)| ($upstream_repo.join(u), $downstream_repo.join(d)))
        .for_each(|(upstream_file, downstream_file)| {
            assert_eq!(
                std::fs::read(&upstream_file).expect(&format!("couldnt read {}",&upstream_file.to_string_lossy()))
                    ,std::fs::read(&downstream_file).expect(&format!("couldnt read {}",&downstream_file.to_string_lossy()))
            )
        });
};
}

    #[macro_export]
    macro_rules! assert_repos_not_equal {
( $upstream_repo:expr,$downstream_repo:expr) => {
    let mut upstream_file_list = common::get_all_relative_paths($upstream_repo, true);
    let mut downstream_file_list = common::get_all_relative_paths($downstream_repo, true);
    //remove files under the `.git` directory

    let is_git_directory = |name: &str| -> bool { name.starts_with(".git/") };

    //don't read the update count file, it will never be equal and is irrelvant to directory equality for our uses

    let is_update_count_file = |name: &str| -> bool { name == "lorry-update-count" };

    upstream_file_list = upstream_file_list
        .into_iter()
        .filter(|s| !is_git_directory(s))
        .filter(|s| !is_update_count_file(s))
        .collect();

    downstream_file_list = downstream_file_list
        .into_iter()
        .filter(|s| !is_git_directory(s))
        .filter(|s| !is_update_count_file(s))
        .collect();


    if upstream_file_list.len() == downstream_file_list.len() {



    upstream_file_list.sort();
    downstream_file_list.sort();

    let file_pairs = upstream_file_list.iter().zip(downstream_file_list.iter());

    assert!(
        file_pairs
            .map(|(u, d)| ($upstream_repo.join(u), $downstream_repo.join(d)))
            .filter(|(upstream_file, downstream_file)| {
                std::fs::read(upstream_file).expect("couldnt read upstream")
                    != std::fs::read(downstream_file).expect("couldnt read downstream")})
            .collect::<Vec<_>>()
            .len()
            != 0
    );
}
};
}
}

pub fn run_cmd<P: AsRef<Path>>(local: P, cmd: &str, args: &[&str]) -> bool {
    let mut child_process = std::process::Command::new(cmd);

    child_process
        .args(args)
        .env("GIT_CEILING_DIRECTORIES", local.as_ref().parent().unwrap());

    println!("Running: {cmd} {:?}", args);
    let child_output = child_process
        .current_dir(local)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("Unable to run subcommand");
    //if !child_output.status.success() {
    println!("Status was: {:?}", child_output.status.code());
    println!("Stdout was:\n{:?}", String::from_utf8(child_output.stdout));
    println!("Stderr was:\n{:?}", String::from_utf8(child_output.stderr));
    //}
    child_output.status.success()
}
