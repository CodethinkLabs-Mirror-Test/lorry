#!/usr/bin/env sh
set -e

DOCKER="podman"
MAILPIT_VERSION="v1.27.0"

IMAGE_NAME="registry.gitlab.com/codethinklabs/lorry/lorry2/mailpit:$MAILPIT_VERSION"

if [ "$1" = "-ci" ]; then
  DOCKER_ARGS="-d"
else
  DOCKER_ARGS="--rm -ti"
fi

$DOCKER run $DOCKER_ARGS \
  --name lorry-gitlab-notification-test \
  --publish 1025:1025 \
  --publish 8025:8025 \
  $IMAGE_NAME
