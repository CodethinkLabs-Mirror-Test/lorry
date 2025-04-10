#!/usr/bin/env sh
# Tag a new release of Lorry
# Make sure you have https://github.com/tamasfe/taplo installed.
set -e

TMP_ANNOTATE_PATH="/tmp/lorry-annotation.txt"

if [ -z "$1" ] ; then
	printf "Usage: release.sh VERSION\n"
	exit 1
fi

git diff --quiet || {
	printf "Repository is dirty, commit all changes first.\n"
	exit 1
}

VERSION="$1"
echo "$VERSION" | grep '^v' 1>/dev/null || {
	printf "Version must start with a 'v', got $VERSION"
	exit 1
}

CRATE_VERSION="$(echo $VERSION | sed 's/^.//')"

_check_version() {
	_PKG_VERSION="$(cat "$1/Cargo.toml" | taplo get -o json | jq -r .package.version)"
	echo "$_PKG_VERSION"
	if [ ! "$_PKG_VERSION" == "$CRATE_VERSION" ] ; then
		printf "$1/Cargo.toml is not up to date\n"
		exit 1
	fi
}

# All packages are currently bound together, in the future we may separate
# workerlib and lorry to be versioned independently.
_check_version "lorry"
_check_version "workerlib"
_check_version "git-server"

PREVIOUS_TAG="$(git describe --tags --abbrev=0)"


printf "Release Lorry version: %s\n\n" "$VERSION" > "$TMP_ANNOTATE_PATH"
git --no-pager log --oneline --no-merges "$PREVIOUS_TAG..HEAD" >> "$TMP_ANNOTATE_PATH"

git tag --sign --edit -a "$VERSION" -F "$TMP_ANNOTATE_PATH"
