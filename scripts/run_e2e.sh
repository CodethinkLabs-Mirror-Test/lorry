#!/usr/bin/env sh

set -ex


mkdir -p lorry/db
mkdir -p db
mkdir -p repos
cp -r .git repos/lorry2
git --git-dir=repos/lorry2 config --local http.receivepack true

./scripts/run_mailpit.sh -ci
./scripts/run_gitlab.sh -ci
./scripts/wait_until_gitlab_is_ready.sh
. ./scripts/request_gitlab_token.sh
SQLX_OFFLINE=true cargo run --bin git-server &
SQLX_OFFLINE=true cargo test -- --ignored
podman kill lorry-gitlab-notification-test
podman rm lorry-gitlab-notification-test
podman kill lorry-gitlab-integration-test
podman rm lorry-gitlab-integration-test
