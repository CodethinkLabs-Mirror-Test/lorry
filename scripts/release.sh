#!/bin/sh
# Tag a new release of Lorry
set -e

TMP_ANNOTATE_PATH="/tmp/lorry-annotation.txt"

if [ -z "$1" ] ; then
	printf "Usage: release.sh VERSION\n"
	exit 1
fi

TAG="$1"

PREVIOUS_TAG="$(git describe --tags --abbrev=0)"

LORRY_VERSION=$(cargo pkgid -p lorry | cut -d "#" -f2)
WORKERLIB_VERSION=$(cargo pkgid -p workerlib | cut -d "#" -f2)
PROPOSED_VERSION=$(echo $TAG | cut -c2-)

if [ "$LORRY_VERSION" != "$WORKERLIB_VERSION" ] || [ "$LORRY_VERSION" != "$PROPOSED_VERSION" ] || [ "$WORKERLIB_VERSION" != "$PROPOSED_VERSION" ]; then
	printf "There is a version mismatch between the tag %s and current versions of cargo packages\n" "$TAG"
	exit 1
fi

printf "Release Lorry version: %s\n\n" "$TAG" > "$TMP_ANNOTATE_PATH"
git --no-pager log --oneline --no-merges "$PREVIOUS_TAG..HEAD" >> "$TMP_ANNOTATE_PATH"

git tag --sign --edit -a "$TAG" -F "$TMP_ANNOTATE_PATH"
