#!/usr/bin/env bash
# The demo: a view over Postgres and a stream, kept current and sent to a
# second process, both killed while a writer goes on. Starts Postgres and
# Kafka (tools/streaming), builds, runs for half a minute and checks the end.
set -euo pipefail
root=$(cd "$(dirname "$(readlink -f "$0")")/../../.." && pwd)
"$root/tools/streaming/postgres.sh" start
"$root/tools/streaming/kafka.sh" start
export NQL_TEST_POSTGRES=${NQL_TEST_POSTGRES:-postgres://nql@localhost:54329/postgres}
export NQL_TEST_KAFKA=${NQL_TEST_KAFKA:-localhost:9092}
cd "$root"
cargo test --quiet --release -p nq --test live -- --nocapture
