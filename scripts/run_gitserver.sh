#!/usr/bin/env sh
# Run Lorry's debugging git server, useful if you don't want to run gitlab
# or you need to inspect git commands sent by lorry to the downstream server.

rm -rf repos

mkdir -p repos/upstream
mkdir repos/tmp

pushd repos/upstream 
git init --bare repo-a
popd

git init repos/tmp/repo-a
pushd repos/tmp/repo-a
echo 'Hello Lorry' > README.md
git add --all
git commit -m 'init'
git remote add origin ../../upstream/repo-a
git push origin main
popd

target/debug/git-server --level DEBUG --auth 'root:insecure1111' repos/upstream
