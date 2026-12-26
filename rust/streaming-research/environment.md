# Streaming spike: what this container runs

Probed 2026-12-26: 4 cores, 15 GB, Linux 6.18, rustc/cargo 1.100.1, Java 21, Docker 29.10,
PostgreSQL 16.16. Scripts: `rust/tools/streaming/`; run them as root.

```sh
T=rust/tools/streaming
$T/kafka.sh start|stop; $T/kafka.sh topic NAME PARTITIONS; $T/kafka.sh produce NAME < lines
$T/postgres.sh start|stop|reset        # postgres://nql@localhost:54329/postgres
python3 $T/snapshot_check.py           # snapshot + slot is exact under concurrent writers
```

## Kafka

- Images pull through the proxy: `apache/kafka-native` (213 MB), `apache/kafka` (705 MB),
  `redpandadata/redpanda` (574 MB). The tarball fallback was not needed.
- `kafka.sh` runs `apache/kafka-native` (Apache Kafka, KRaft, one node): ready in about 1 s,
  about 190 MB of memory. It has no CLI tools, so `topic` and `produce` run them from
  `apache/kafka` (4.4.0) with `--network host`, about 2 s per call (JVM start).
  Redpanda also starts in about 1 s but took 950 MB with `--smp 1`, and is not Kafka.
- The scripts start `dockerd` if needed (log: `/tmp/dockerd.log`).
- `produce` reads `key<TAB>value`, or a line without a tab as a value with a null key.
  4.4 spells the flags `--reader-property` and `--command-property`.
- `stop` removes the container and all data. For a broker-restart test use
  `docker restart nql-kafka`.
- The broker keeps the image's defaults. Setting any `KAFKA_*` variable on the image
  replaces its whole default config, not one key.
- Auto topic creation is on by default: producing to a mistyped topic creates it.

## Rust client: use `rdkafka`

Probes wrote 1000 records to each of 3 partitions and read from offset 500 (500 per
partition). Release builds are cold with sources already fetched; crates include tokio.

| | rdkafka 0.40 | rskafka 0.6.0 | krafka 0.43.1 |
|---|---|---|---|
| Kind | binds librdkafka 2.16 (built from source) | pure Rust | pure Rust |
| Cold release / cold debug build | 27 s / 24 s | 42 s / 24 s | 119 s / 68 s |
| Release rebuild of the probe | 1.5 s | 4.4 s | 20 s |
| Stripped binary | 3.7 MB | 3.5 MB | 7.9 MB |
| Dependency crates (normal + build) | 41 | 91 | 96 |
| Partitions, explicit offsets, watermarks, no group | yes (see below) | yes | yes |
| acks=all, chosen partition | yes | yes (acks=-1 fixed) | yes |
| Keyed partitioner | yes | not in `PartitionClient` | yes |
| Idempotence, transactions, read_committed | yes | no | yes |
| Maturity | ~11M recent downloads | released 2025-03 | 165k; 0.37–0.43 within 11 days |

`rdkafka` builds here with no extra packages (gcc, make, zlib present; libz is linked
dynamically). It has everything needed and compiles fastest. `krafka` also passed every
check, including transactions; take it only if a C dependency is unacceptable. It was not
measured for throughput, nor was any client.

`rdkafka` gotchas:

- `assign` without `group.id` fails (`Local: Unknown group`). Set any `group.id` and
  `enable.auto.commit=false`; with `assign` (not `subscribe`) no group is joined.
- Its default partitioner is not Java's. Set `partitioner=murmur2_random` so a key lands
  where the console producer and Java clients put it.
- `BaseProducer`/`BaseConsumer` need no async runtime. Calls used: `fetch_metadata`,
  `fetch_watermarks`, `assign` with `Offset::Offset(n)`, `poll`, `init_transactions`,
  `begin_transaction`, `commit_transaction`, `abort_transaction`.
- Transaction markers take offsets: 2 one-record transactions (one aborted) gave high
  watermark 4. Never count records as `watermark - start`.
- zstd needs the crate's `zstd` feature; TLS/SASL need `ssl`/`sasl` (not tried).

## Postgres

`postgres.sh` keeps a cluster in `/var/lib/nql-streaming-pg`, run by user `postgres`, with
`wal_level=logical`, trust auth, superuser `nql`, `fsync=off`,
`max_slot_wal_keep_size=1GB`; start takes under a second. This is the URL the Rust tests
read from `NQL_TEST_POSTGRES` (`rust/guide/README.md`; CI does not set it), and
`cargo test -p nql-postgres` passes against it.

### SQL (all over a plain connection)

```sql
CREATE PUBLICATION p FOR TABLE t, u;   -- BEFORE the slot and the changes
SELECT * FROM pg_create_logical_replication_slot('s', 'pgoutput');   -- (s, 0/3595990)
SELECT lsn, xid, data FROM pg_logical_slot_peek_binary_changes(
  's', NULL, NULL, 'proto_version', '1', 'publication_names', 'p');
SELECT * FROM pg_replication_slot_advance('s', '0/194A390');
SELECT pg_drop_replication_slot('s');
```

- A publication created after a change fails the peek (`publication "p" does not exist`,
  from the change callback) until the slot is advanced past that change.
- Slot creation fails in a transaction that has written, and waits for running write
  transactions to finish (2.6 s behind a `pg_sleep(3)` writer).
- Peek returns whole transactions in commit order. Rolled-back transactions and
  savepoints are absent; subtransaction changes carry the top-level xid.
- The `lsn` of a Commit row is its end LSN: advance to it to consume up to that commit.
  Advancing is persisted lazily, so after a server crash old changes can come again.
- `Relation` messages precede a table's first change in each peek call (not each
  transaction); cache them by oid while reading one result.
- Each peek decodes again from the slot's restart point, so advance regularly.
  An unconsumed slot retains WAL (here up to 1 GB, then it is invalidated).
- A table in an update-publishing publication with no replica identity (no primary key,
  not FULL) rejects `UPDATE`/`DELETE` at the writer.

### pgoutput bytes (proto_version 1)

Integers are big-endian. Strings are NUL-terminated. A row is `int16 ncols`, then per
column `6e`='n' null, `75`='u' unchanged TOAST (no bytes), or `74`='t' `int32 len` + text.
`t(id int PRIMARY KEY, name text, big text)` has oid `00004001` below. Decoder:
`rust/tools/streaming/pgoutput.py`.

```
Begin    42 | 0000000001946048 final_lsn | 000306898beb35d0 µs since 2000 | 000002df xid
Commit   43 | 00 flags | 0000000001946048 commit_lsn | 0000000001946078 end_lsn | 000306898beb35d0
Relation 52 | 00004001 oid | 7075626c696300 "public" | 7400 "t" | 64 identity 'd' (FULL: 66 'f')
            | 0003 ncols | 01 is-key | 696400 "id" | 00000017 int4 | ffffffff typmod
            | 00 | 6e616d6500 "name" | 00000019 text | ffffffff
            | 00 | 62696700 "big"   | 00000019      | ffffffff        (FULL: every is-key is 01)
```

Under `REPLICA IDENTITY DEFAULT`:

```
insert (1,'ann',null)
  49 00004001 4e 'N' 0003  74 00000001 31  74 00000003 616e6e  6e
update name='bob'            only the new row; no old key
  55 00004001 4e 'N' 0003  74 00000001 31  74 00000003 626f62  6e
update id=2 (primary key)    'K' = old key, non-key columns null; then the new row
  55 00004001 4b 'K' 0003  74 00000001 31  6e 6e
              4e 'N' 0003  74 00000001 32  74 00000003 626f62  6e
delete
  44 00004001 4b 'K' 0003  74 00000001 32  6e 6e
truncate t, u                one message for both, after both Relation messages
  54 00000002 nrel | 00 options (1 CASCADE, 2 RESTART IDENTITY) | 00004001 00004008
update name='dog', big is an unchanged TOASTed value
  55 00004001 4e 'N' 0003  74 00000001 33  74 00000003 646f67  75 'u'
```

Under `REPLICA IDENTITY FULL` the old row is `4f`='O' with all columns:

```
insert   as under DEFAULT
update   55 00004001 4f 0003 74 00000001 31  74 00000003 616e6e  6e
                     4e 0003 74 00000001 31  74 00000003 626f62  6e
update id=2: the same shape, 'O' (1,'bob',null) then 'N' (2,'bob',null)
delete   44 00004001 4f 0003 74 00000001 32  74 00000003 626f62  6e
unchanged TOAST
         55 00004001 4f 0003 74.. '3'  74.. 'dog'  74 00000bb8 (all 3000 bytes of 'x')
                     4e 0003 74.. '3'  74.. 'eel'  75 'u'
```

So under FULL an unchanged TOASTed value is still `u` in the new row: take it from `O`.
Under DEFAULT it is not sent at all: the reader must already hold it.

A transaction over two tables (`insert into t (5,'fox')`, `insert into u (1,10)`; `u` is
`(k int PK, n int)`, oid `00004008`) is one Begin..Commit:

```
B  42 000000000194a360 000306898beb8346 000002ed
R  t
I  49 00004001 4e 0003 74 00000001 35  74 00000003 666f78  6e
R  u  52 00004008 7075626c696300 7500 64 0002 01 6b00 00000017 ffffffff 00 6e00 00000017 ffffffff
I  49 00004008 4e 0002 74 00000001 31  74 00000002 3130
C  43 00 000000000194a360 000000000194a390 000306898beb8346
```

### Snapshot then stream, exactly once

`CREATE_REPLICATION_SLOT ... EXPORT_SNAPSHOT` needs the replication protocol. Over SQL:

```sql
SELECT pg_create_logical_replication_slot('s', 'pgoutput');   -- 1. slot first, own transaction
BEGIN ISOLATION LEVEL REPEATABLE READ;                        -- 2.
LOCK TABLE t, u IN ACCESS SHARE MODE;                         -- before the first query
SELECT pg_current_snapshot(), pg_current_wal_lsn();           -- e.g. 5985:6134:5985,5988
SELECT * FROM t; SELECT * FROM u;
COMMIT;
```

3. In the stream, drop a whole transaction if the xid in its Begin is visible in the
   snapshot `xmin:xmax:xip`: `xid < xmin`, or `xid < xmax and xid not in xip`.

- Begin's xid is 32-bit, the snapshot's ids are 64-bit: compare the low 32 bits modulo 2^32.
- Once the stream passes the LSN read in step 2, no later transaction can be visible in
  the snapshot; stop testing then (this also avoids wraparound). `snapshot_check.py`
  tests every transaction and does not exercise this shortcut.
- The `LOCK` matters because `TRUNCATE` and table rewrites are not MVCC-safe: without it
  a table truncated after the snapshot reads as empty (documented behaviour, not tried).

`snapshot_check.py`: 8 pgbench writers (two tables, savepoints, rollbacks, slow and
multi-statement transactions), slot created mid-run, applied strictly (each old row must
equal the held one). 3 runs: about 6,400 transactions applied and 850–910 skipped, 0 apply
errors, final state equal. With the skip rule disabled: 451 apply errors, although the
final rows still matched, so compare each change, not only the end state.
