#!/usr/bin/env sh

set -ex


mkdir -p lorry/db
mkdir -p db
mkdir -p repos
git clone --bare . repos/lorry2
git --git-dir=repos/lorry2 config --local http.receivepack true
# Ensure main branch exists and points to current HEAD
current_commit=$(git rev-parse HEAD)
git --git-dir=repos/lorry2 update-ref refs/heads/main $current_commit
git --git-dir=repos/lorry2 symbolic-ref HEAD refs/heads/main

./scripts/run_mailpit.sh -ci
./scripts/run_gitlab.sh -ci
cargo run --bin git-server &
SQLX_OFFLINE=true cargo test --no-run
./scripts/wait_until_gitlab_is_ready.sh
. ./scripts/request_gitlab_token.sh
cargo test -- --ignored
podman kill lorry-gitlab-notification-test
podman rm lorry-gitlab-notification-test
podman kill lorry-gitlab-integration-test
podman rm lorry-gitlab-integration-test
