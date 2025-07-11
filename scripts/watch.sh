#!/usr/bin/env sh
# script to run lorry components and reload them when code changes
set -e

BINARY_NAME="lorry"
CONFIG_FILE="lorry.example.toml"

echo "NOTE: this script breaks forced shutdown as sending interrupt will signal cargo watch to terminate \n"

# cargo watch crashes due to not being able to access .gitlab-container
# so you have to explicitly tell it what to watch instead of using --ignore
cargo watch -w lorry -w workerlib \
	-x "run --bin $BINARY_NAME -- --config $CONFIG_FILE"
