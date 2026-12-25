#!/bin/bash
# Does what the official images do: sets up a server, runs the scripts, and
# only then listens to others.
set -euo pipefail
data=/tmp/data
echo "$POSTGRES_PASSWORD" >/tmp/password
initdb -D $data -E UTF8 --locale=C --auth=md5 --pwfile=/tmp/password >/dev/null
# It does not know `all` as an address.
echo "host all all 0.0.0.0/0 md5" >>$data/pg_hba.conf
export PGPASSWORD=$POSTGRES_PASSWORD
pg_ctl -D $data -w -o "-c listen_addresses=''" start >/dev/null
# This old `psql` takes the password for `app` only from a file.
echo "*:*:*:app:lab-app-password" >~/.pgpass
echo "*:*:*:postgres:$POSTGRES_PASSWORD" >>~/.pgpass
chmod 600 ~/.pgpass
unset PGPASSWORD
psql -q -v ON_ERROR_STOP=1 -d postgres -f /docker-entrypoint-initdb.d/01-lab.sql
pg_ctl -D $data -w -m fast stop >/dev/null
exec postgres -D $data -c "listen_addresses=*" -c fsync=off
