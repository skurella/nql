#!/usr/bin/env bash
# A scratch Postgres with logical replication on localhost:54329:
#   NQL_TEST_POSTGRES=postgres://nql@localhost:54329/postgres
#   postgres.sh start | stop | reset    # reset: stop and delete the cluster
# Run as root; the server runs as the `postgres` user. Trust authentication, fsync off.
set -euo pipefail
bin=$(ls -d /usr/lib/postgresql/*/bin | sort -V | tail -1)
dir=/var/lib/nql-streaming-pg
port=54329

as_pg() { (cd / && runuser -u postgres -- "$@"); }
running() { [ -f $dir/data/PG_VERSION ] && as_pg "$bin/pg_ctl" -D $dir/data status >/dev/null 2>&1; }

case "${1:-}" in
  start)
    running && exit 0
    if [ ! -f $dir/data/PG_VERSION ]; then
      install -d -o postgres -g postgres $dir
      as_pg "$bin/initdb" -D $dir/data -U nql -A trust -E UTF8 --no-sync >/dev/null
    fi
    as_pg "$bin/pg_ctl" -D $dir/data -l $dir/log -w start -o \
      "-p $port -c listen_addresses=localhost -c unix_socket_directories=$dir \
       -c wal_level=logical -c max_replication_slots=20 -c max_wal_senders=20 \
       -c max_slot_wal_keep_size=1GB -c fsync=off" >/dev/null
    ;;
  stop)
    if running; then as_pg "$bin/pg_ctl" -D $dir/data -m fast -w stop >/dev/null; fi
    ;;
  reset)
    "$0" stop
    rm -rf $dir
    ;;
  *)
    echo "usage: $0 start|stop|reset" >&2
    exit 2
    ;;
esac
