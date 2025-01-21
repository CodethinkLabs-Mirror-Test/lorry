#!/bin/sh

if [ -n "$CI" ]; then
    HOSTNAME="docker"
else
    HOSTNAME="localhost"
fi

GITLAB_ROOT_OAUTH=$(curl \
    --silent \
    --data-urlencode "grant_type=password" \
    --data-urlencode "username=root" \
    --data-urlencode "password=insecure1111" \
    $HOSTNAME:9999/oauth/token | jq -r ".access_token")

GITLAB_ROOT_PAT=$(curl \
    --silent \
    --request POST \
    --header "Authorization: Bearer $GITLAB_ROOT_OAUTH" \
    --data "name=lorry" \
    --data "scopes[]=api,read_repository,write_repository" \
    $HOSTNAME:9999/api/v4/users/1/personal_access_tokens | jq -r ".token")

# Function to check if the script is being sourced
is_sourced() {
    # Sourced
    if [ -n "$ZSH_VERSION" ]; then
        case $ZSH_EVAL_CONTEXT in *:file:*) return 0;; esac
    else
        case ${0##*/} in dash|-dash|bash|-bash|ksh|-ksh|sh|-sh) return 0;; esac
    fi

    # Not sourced
    return 1
}

# Ensure the script is being `source`d
if ! is_sourced; then
    echo "File is not being sourced"
    echo "Run 'source ./scripts/request_gitlab_token.sh'"
    exit 1
fi

# Ensure the GitLab PAT was fetched
if [ -z $GITLAB_ROOT_PAT ] ;
then
    printf "Failed to get a GitLab PAT (is GitLab running?)\n"
    return 1
else
    printf "Lorry GitLab PAT is %s\n" "$GITLAB_ROOT_PAT"
fi

case "$1" in
    "file")
        # Use a file
        echo "$GITLAB_ROOT_PAT" > .token
        ;;
    *)
        # Don't use a file
        export LORRY_GITLAB_PRIVATE_TOKEN="$GITLAB_ROOT_PAT"
        ;;
esac
