#!/bin/sh
# Simple script to launch a local instance of Gitlab via podman
# TODO: Make this callable from distributed/tests/common/mod.rs
set -e

DOCKER="podman"
IMAGE_NAME="docker.io/gitlab/gitlab-ce:16.9.0-ce.0"
GITLAB_HOME="./gitlab"

GITLAB_HTTP_PORT=9999
GITLAB_SSH_PORT=2022
GITLAB_INSECURE_PASSWORD=insecure1111

mkdir -p gitlab/config
mkdir -p gitlab/logs
mkdir -p gitlab/data

$DOCKER run --rm -ti \
  --hostname gitlab.example.com \
  --env GITLAB_ROOT_PASSWORD=$GITLAB_INSECURE_PASSWORD \
  --env GITLAB_OMNIBUS_CONFIG="external_url 'http://127.0.0.1'" \
  --publish $GITLAB_HTTP_PORT:80 --publish $GITLAB_SSH_PORT:22 \
  --name lorry-gitlab-integration-test \
  --volume $GITLAB_HOME/config:/etc/gitlab \
  --volume $GITLAB_HOME/logs:/var/log/gitlab \
  --volume $GITLAB_HOME/data:/var/opt/gitlab \
  --shm-size 256m \
  $IMAGE_NAME
