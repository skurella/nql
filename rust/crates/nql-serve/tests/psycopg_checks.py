"""What psycopg 3 does against a server with the test data; see psycopg.rs."""

import datetime as dt
import sys
import threading
from decimal import Decimal

import psycopg

dsn = f"host=127.0.0.1 port={sys.argv[1]} user=tester dbname=nql password=secret"


def expect(got, wanted):
    assert got == wanted, f"{got!r} != {wanted!r}"


ROW = (
    "abc",
    -7,
    0.1,
    True,
    dt.datetime(2024, 1, 2, 3, 4, 5, 500000, tzinfo=dt.timezone.utc),
    dt.date(1999, 12, 31),
    b"\x00\xff\x10",
    Decimal("-12345.67"),
    ["a", 'b "c"'],
    {"name": "Ada"},
)

# Not autocommit: psycopg sends BEGIN by itself.
with psycopg.connect(dsn) as conn:
    for binary in (False, True):
        with conn.cursor(binary=binary) as cur:
            rows = cur.execute("commits").fetchall()
            expect(rows[0], ROW)
            expect(rows[1], ("def",) + (None,) * 7 + ([], None))
            expect([c.name for c in cur.description][:3], ["sha", "n", "ratio"])
            expect(cur.description[7].precision, 10)
            expect(cur.description[7].scale, 2)
            got = [r[0] for r in cur.execute("amounts").fetchall()]
            units = (0, 1, -1, 9999, 10000, -100010000, 1234567890123456)
            expect(got, [Decimal(n).scaleb(-4) for n in units])
    conn.commit()

    # Prepared on the server, by the extended protocol; after five times
    # psycopg does it by itself.
    for _ in range(8):
        expect(conn.execute("big[:2].n").fetchall(), [(0,), (1,)])
    expect(conn.execute("big[:2].n", prepare=True).fetchall(), [(0,), (1,)])

    try:
        conn.execute("commits.{nope}", prepare=True)
    except psycopg.errors.SyntaxErrorOrAccessRuleViolation as error:
        expect(error.diag.statement_position, "10")
    else:
        raise AssertionError("no error")
    conn.rollback()

    try:
        conn.execute("big[n < %s]", (3,))
    except psycopg.errors.FeatureNotSupported as error:
        assert "parameters" in str(error), error
    else:
        raise AssertionError("parameters taken")
    conn.rollback()

    # A server-side cursor is SQL's DECLARE, which this server refuses.
    try:
        with conn.cursor(name="named") as cur:
            cur.execute("big")
    except psycopg.errors.SyntaxError as error:
        assert "speaks NQL" in str(error), error
    conn.rollback()

with psycopg.connect(dsn, autocommit=True) as conn:
    with conn.pipeline():
        cursors = [conn.execute(f"[{i}]") for i in range(20)]
    expect([c.fetchone()[0] for c in cursors], list(range(20)))

    # Row by row. (Last: psycopg fails in a pipeline after a stream, on PostgreSQL
    # too.)
    with conn.cursor() as cur:
        expect(sum(1 for _ in cur.stream("big[:10000]")), 10000)
    # Cancelled from another thread.
    timer = threading.Timer(0.3, conn.cancel_safe)
    timer.start()
    try:
        conn.execute("count(endless)")
    except psycopg.errors.QueryCanceled:
        pass
    else:
        raise AssertionError("not cancelled")
    expect(conn.execute("[1]").fetchone(), (1,))

try:
    psycopg.connect(dsn.replace("secret", "wrong"))
except psycopg.OperationalError as error:
    assert "password authentication failed" in str(error), error
else:
    raise AssertionError("let in")
