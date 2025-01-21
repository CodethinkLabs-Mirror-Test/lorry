if [ -n "$CI" ]; then
  DOCKER="docker"
else
  DOCKER="podman"
fi

printf 'Waiting for GitLab container to become healthy\n'

until test -n "$($DOCKER ps --quiet --filter name=lorry-gitlab-integration-test --filter health=healthy)"; do
  printf "%s\n" "$($DOCKER ps --format="{{.Status}}")"
  sleep 5
done

echo
echo "GitLab is healthy"
