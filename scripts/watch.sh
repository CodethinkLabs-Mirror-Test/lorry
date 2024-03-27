#!/bin/sh
# script to run lorry components and reload them when code changes
set -e

BINARY_NAME="$1"

if [ "$BINARY_NAME" == "" ] ; then
	BINARY_NAME="lorry-controller"
fi

echo $BINARY_NAME

if [ "$BINARY_NAME" == "lorry-controller" ] ; then
	CONFIG_FILE="controller.conf"
fi

if [ "$BINARY_NAME" == "lorry-worker" ] ; then
	CONFIG_FILE="worker.conf"
fi

cargo watch --why --ignore db -x "run --bin $BINARY_NAME -- --config $CONFIG_FILE"
