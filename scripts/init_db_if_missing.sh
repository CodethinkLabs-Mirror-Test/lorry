#!/bin/sh
set -e

DB_PATH="db/lorry.db"
DB_URL="sqlite://${DB_PATH}"

mkdir -p "$(dirname "${DB_PATH}")"

if [ ! -f ${DB_PATH} ]; then
	sqlx database create --database-url "${DB_URL}"
	sqlx migrate run --source distributed/migrations --database-url "${DB_URL}"
fi
