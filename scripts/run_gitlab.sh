#!/bin/sh
# Simple script to launch a local instance of Gitlab via podman
# TODO: Make this callable from distributed/tests/common/mod.rs
set -e

GITLAB_VERSION="16.9.0-ce.0"
GITLAB_HTTP_PORT=9999
GITLAB_GITALY_PORT=8075
# GITLAB_SSH_PORT=2022
GITLAB_INSECURE_PASSWORD=insecure1111

DOCKER="podman"
IMAGE_NAME="docker.io/gitlab/gitlab-ce:$GITLAB_VERSION"
GITLAB_HOME="$PWD/.gitlab-container"

mkdir -p "$GITLAB_HOME/config"
mkdir -p "$GITLAB_HOME/logs"
mkdir -p "$GITLAB_HOME/data"

make_config() {
  printf "external_url \'http://127.0.0.1:$GITLAB_HTTP_PORT\';"
  printf "gitlab_rails['lfs_enabled'] = true;" 
  printf "nginx['listen_port'] = $GITLAB_HTTP_PORT;"
  printf "gitaly['configuration'] = {listen_addr: '0.0.0.0:8075'}"
}

$DOCKER run --rm -ti \
  --hostname gitlab.example.com \
  --env GITLAB_ROOT_PASSWORD=$GITLAB_INSECURE_PASSWORD \
  --env GITLAB_OMNIBUS_CONFIG="$(make_config)" \
  --publish $GITLAB_HTTP_PORT:$GITLAB_HTTP_PORT \
  --publish $GITLAB_GITALY_PORT:$GITLAB_GITALY_PORT \
  --name lorry-gitlab-integration-test \
  --volume $GITLAB_HOME/config:/etc/gitlab \
  --volume $GITLAB_HOME/logs:/var/log/gitlab \
  --volume $GITLAB_HOME/data:/var/opt/gitlab \
  --shm-size 256m \
  $IMAGE_NAME
