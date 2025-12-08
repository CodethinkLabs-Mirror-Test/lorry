#!/usr/bin/env bash
# Mirror various container images used in the build process of Lorry into
# Gitlab.
#
# DEBIAN_TARGET_IMAGE - Runtime container for Lorry CLI tool
# RUST_TARGET_IMAGE   - Build image for Lorry CLI and use in CI
# PODMAN_TARGET_IMAGE - Podman binary used for uploading Lorry container.
set -ex

# Change this value to update the version of Rust used in builds.
RUST_TOOLCHAIN_VERSION="1.88.0"
HERMES_VERSION="v0.3.0"

REGISTRY="registry.gitlab.com"
NAMESPACE="codethinklabs/lorry/lorry2"

MIRRORS=(
  "docker://docker.io/library/alpine:3 docker://$REGISTRY/$NAMESPACE/alpine:3"
  "docker://docker.io/library/debian:bookworm docker://$REGISTRY/$NAMESPACE/debian:bookworm"
  "docker://quay.io/podman/stable:v5 docker://$REGISTRY/$NAMESPACE/podman:v5"
  "docker://docker.io/gitlab/gitlab-ce:17.11.2-ce.0 docker://$REGISTRY/$NAMESPACE/gitlab-ce:17.11.2-ce.0"
  "docker://docker.io/library/rust:1.88.0-bookworm docker://$REGISTRY/$NAMESPACE/rust:1.88.0-bookworm"
  "docker://docker.io/axllent/mailpit:v1.27.0 docker://$REGISTRY/$NAMESPACE/mailpit:v1.27.0"
)

BASE_BUILD_IMAGE="quay.io/podman/stable:v5"
TARGET_BUILD_IMAGE="$REGISTRY/$NAMESPACE/ci:v5-$RUST_TOOLCHAIN_VERSION"

podman login "$REGISTRY"

echo "Setting up build image"

podman build \
  --build-arg BASE_BUILD_IMAGE="$BASE_BUILD_IMAGE" \
  --build-arg HERMES_VERSION="$HERMES_VERSION" \
  --build-arg RUST_TOOLCHAIN_VERSION="$RUST_TOOLCHAIN_VERSION" \
  -t $TARGET_BUILD_IMAGE \
  -f Containerfile.build
podman push "$TARGET_BUILD_IMAGE"

echo "Mirroring other images"

for mirror in "${MIRRORS[@]}"; do
  src="$(echo "$mirror" | cut -d ' ' -f 1)"
  dst="$(echo "$mirror" | cut -d ' ' -f 2)"
  echo "Mirroring $src -> $dst"
  skopeo copy --all "$src" "$dst"
done
