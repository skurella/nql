#!/usr/bin/env python3
"""Check that a snapshot plus a pgoutput slot gives each change exactly once, under writers.

Needs the server of postgres.sh. Creates and drops the database `snapshot_check`.
"""

import pathlib
import subprocess
import sys
import tempfile
import time

from pgoutput import decode

SERVER = "postgres://nql@localhost:54329"
TABLES = ("t", "u")
PGBENCH = max(pathlib.Path("/usr/lib/postgresql").glob("*/bin/pgbench"))

# Autocommit and multi-statement, two-table, rolled-back and slow transactions.
WRITERS = r"""
\set a random(1, 300)
\set b random(1, 300)
BEGIN;
INSERT INTO t VALUES (:a, 1) ON CONFLICT (id) DO UPDATE SET n = t.n + 1;
SAVEPOINT s;
INSERT INTO u VALUES (:b, 1) ON CONFLICT (id) DO UPDATE SET n = u.n + 1;
\if :a % 5 = 0
ROLLBACK TO s;
\endif
\if :b % 7 = 0
SELECT pg_sleep(0.05);
\endif
DELETE FROM t WHERE id = :b;
\if :a % 11 = 0
ROLLBACK;
\else
COMMIT;
\endif
UPDATE u SET n = n + 1 WHERE id = :a;
"""


def psql(database: str, sql: str) -> list[list[str]]:
    command = ["psql", f"{SERVER}/{database}", "-XqAt", "-F", "|", "-v", "ON_ERROR_STOP=1", "-f", "-"]
    out = subprocess.run(command, input=sql, check=True, capture_output=True, text=True).stdout
    return [line.split("|") for line in out.splitlines()]


def visible(xid: int, snapshot: str) -> bool:
    """Whether the committed transaction `xid` (32 bits, from Begin) is in the snapshot."""
    xmin, xmax, running = snapshot.split(":")

    def precedes(a: int, b: int) -> bool:  # modulo 2^32, as transaction ids wrap
        return (a - b) % 2**32 >= 2**31

    if precedes(xid, int(xmin) % 2**32):
        return True
    if not precedes(xid, int(xmax) % 2**32):
        return False
    return xid not in {int(x) % 2**32 for x in running.split(",") if x}


def main() -> int:
    psql("postgres", "DROP DATABASE IF EXISTS snapshot_check WITH (FORCE); CREATE DATABASE snapshot_check;")
    db = "snapshot_check"
    for table in TABLES:
        psql(db, f"CREATE TABLE {table}(id int PRIMARY KEY, n int); ALTER TABLE {table} REPLICA IDENTITY FULL;")
    psql(db, "CREATE PUBLICATION p FOR TABLE t, u;")

    with tempfile.NamedTemporaryFile("w", suffix=".sql") as script:
        script.write(WRITERS)
        script.flush()
        writers = subprocess.Popen(
            [PGBENCH, "-n", "-c", "8", "-j", "4", "-T", "6", "--max-tries", "100", "-f", script.name,
             f"{SERVER}/{db}"],
            stdout=subprocess.DEVNULL,
        )
        time.sleep(1.5)
        psql(db, "SELECT pg_create_logical_replication_slot('snapshot_check', 'pgoutput');")
        time.sleep(0.5)  # widen the window of transactions both in the snapshot and in the stream
        # LOCK before the first query: TRUNCATE and table rewrites are not MVCC-safe.
        rows = psql(db, "BEGIN ISOLATION LEVEL REPEATABLE READ;\n"
                        "LOCK TABLE t, u IN ACCESS SHARE MODE;\n"
                        "SELECT 'snapshot', pg_current_snapshot(), pg_current_wal_lsn();\n"
                        + "".join(f"SELECT '{t}', id, n FROM {t};\n" for t in TABLES) + "COMMIT;")
        assert writers.wait() == 0, "pgbench failed"

    snapshot = rows[0][1]
    state = {table: {} for table in TABLES}
    for table, key, n in rows[1:]:
        state[table][key] = n

    messages = psql(db, "SELECT encode(data, 'hex') FROM pg_logical_slot_peek_binary_changes("
                        "'snapshot_check', NULL, NULL, 'proto_version', '1', 'publication_names', 'p');")
    names, skip, counts, errors = {}, False, {True: 0, False: 0}, 0
    for (encoded,) in messages:
        kind, body = decode(bytes.fromhex(encoded))
        if kind == "begin":
            skip = visible(body["xid"], snapshot)
            counts[skip] += 1
        elif kind == "relation":
            names[body["oid"]] = body["name"]
        elif kind in ("insert", "update", "delete") and not skip:
            table = state[names[body["oid"]]]
            old, new = body.get("old"), body.get("new")
            key = (old or new)[0]
            # strict: the old row must be exactly what we hold, and an inserted key absent
            errors += table.get(key) != (old[1] if old else None)
            table.pop(key, None)
            if new:
                table[new[0]] = new[1]

    final = {table: dict(psql(db, f"SELECT id, n FROM {table};")) for table in TABLES}
    psql(db, "SELECT pg_drop_replication_slot('snapshot_check');")
    psql("postgres", "DROP DATABASE snapshot_check WITH (FORCE);")
    exact = errors == 0 and state == final
    print(f"snapshot {snapshot[:60]} rows={len(rows) - 1}")
    print(f"transactions skipped={counts[True]} applied={counts[False]} apply_errors={errors} "
          f"final_state_equal={state == final}")
    return 0 if exact else 1


if __name__ == "__main__":
    sys.exit(main())
