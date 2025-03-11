#!/usr/bin/env sh

LORRY_VERSION=$(cargo pkgid -p lorry | cut -d "#" -f2)
WORKERLIB_VERSION=$(cargo pkgid -p workerlib | cut -d "#" -f2)
LATEST_GIT_TAG=$(git describe --tags --abbrev=0 | cut -c2-)

if [ "$LORRY_VERSION" != "$WORKERLIB_VERSION" ] || [ "$LORRY_VERSION" != "$LATEST_GIT_TAG" ] || [ "$WORKERLIB_VERSION" != "$LATEST_GIT_TAG" ]; then
    printf "Version mismatch\n"
    exit 1
fi

printf "All versions match\n"
exit 0
