#!/usr/bin/env sh
# script to run lorry components and reload them when code changes
set -e

BINARY_NAME="$1"

if [ "$BINARY_NAME" = "" ] ; then
	BINARY_NAME="lorry-controller"
fi

if [ "$BINARY_NAME" = "lorry-controller" ] ; then
	CONFIG_FILE="controller.example.toml"
fi

if [ "$BINARY_NAME" = "lorry-worker" ] ; then
	CONFIG_FILE="worker.example.toml"
fi

# cargo watch crashes due to not being able to access .gitlab-container 
# so you have to explicitly tell it what to watch instead of using --ignore
cargo watch \
	-w distributed -w workerlib -w utils -w logging \
	-x "run --bin $BINARY_NAME -- --config $CONFIG_FILE"
