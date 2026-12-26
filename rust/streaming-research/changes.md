# Changes to nested values: representing, serializing, distributing

Notes for the streaming spike, 2026-12-26. How each claim is known:
**[T]** tested here (Postgres 16.x `pgoutput` over SQL, SQLite session extension through apsw 3.55, npm `fractional-indexing` 4.0.0, Python);
**[R]** read in the project's own docs or source (a checkout or the published package; the URL is its public home);
**[S]** from a search engine's extract of the linked page: the documentation sites are blocked in this session, so I did not open the page;
**[M]** from memory, unchecked. **[D]** my own reasoning about our design.

## 1. Databases that emit changes

**Debezium**
- Envelope `{before, after, source, transaction, op, ts_ms}`; `op` is `c`, `u`, `d`, `r` (snapshot read), also `t` truncate and `m` message. [S] https://docs.redhat.com/en/documentation/red_hat_integration/2022.q3/html/getting_started_with_debezium/viewing-change-events
- A key update is not a `u`: it is a delete of the old key and a create of the new one, tied only by the headers `__debezium.newkey` / `__debezium.oldkey`. [S] https://issues.redhat.com/browse/DBZ-2434 The two can land in different Kafka partitions, so in either order. [S] https://estuary.dev/blog/cdc-primary-key-changes
- An unchanged TOAST value arrives as the string `__debezium_unavailable_value`; it breaks non-string typed columns (https://issues.redhat.com/browse/DBZ-3835) and is written into the target by the JDBC sink's upserts (https://issues.redhat.com/browse/DBZ-9648). [S] https://www.morling.dev/blog/backfilling-postgres-toast-columns-debezium-change-events/
- Transactions: `BEGIN`/`END` events on a separate topic, `END` with an event count per table; each change carries `total_order` and `data_collection_order`. A consumer must buffer and count to get a transaction back. [S] https://debezium-builder.github.io/documentation/reference/1.4/connectors/oracle.html
- At least once: a restart can send events again. [R] https://nightlies.apache.org/flink/flink-docs-master/docs/connectors/table/formats/debezium/ (Flink adds a stateful operator that deduplicates by primary key.)
- Incremental snapshots (DBLog): read a chunk by key order between two watermarks written to the log; a log event inside the window beats the chunk's row of the same key; no locks, resumable per chunk. [S] https://arxiv.org/abs/2010.12597, https://docs.redhat.com/ja/documentation/red_hat_build_of_debezium/1.9.7/html/debezium_user_guide/postgresql-incremental-snapshots It needs a key, and an open bug reports a row emitted as both `r` and `c`. [S] https://issues.redhat.com/browse/DBZ-9006

**Postgres logical decoding**
- `pgoutput`: `B`(final LSN, commit time, xid), `R` relation (columns, replica identity), `I`, `U` (`K` old key *or* `O` old row *or* neither, then `N`), `D`, `T`, `C`(commit LSN, end LSN). Each column is `n` null, `t` text, `b` binary or `u` "unchanged TOASTed value (the actual value is not sent)". [S] https://www.postgresql.org/docs/16/protocol-logicalrep-message-formats.html, [T]
- Replica identity `default` gives no old values except a changed key; `full` gives the whole old row (9,033-byte insert, then a 9,057-byte update to change one number). A table with neither key nor `full` refuses `UPDATE` once published. [T]
- **Key update plus TOAST: `U` with `K(1)` and `N(2, 'ann', u, 11)`: the row has a new key and the big column is still missing.** [T] So remove + insert cannot be built from the message alone.
- One key changed inside a 72 kB `jsonb`: a 72,036-byte `U`. [T] A `dynamic` field's change must be found by diffing.
- `ALTER TABLE … ADD COLUMN tag text DEFAULT 'd'` emits nothing: every row now has `'d'`, and the stream shows it only when a row is next updated, after a new `R`. [T]
- Over SQL, `pg_logical_slot_peek_binary_changes(slot, upto_lsn, upto_nchanges, 'proto_version','1','publication_names','p')` does not consume; `upto_nchanges = 1` returned the whole first transaction (7 messages); `pg_replication_slot_advance(slot, lsn of C)` then drops exactly that transaction. [T] So: peek, apply, make durable, advance. Every peek decodes again from `restart_lsn` (cost not measured).
- After a crash a slot may return to an older LSN and send changes again; the client must remember its last LSN. [S] https://www.postgresql.org/docs/9.6/static/logicaldecoding-explanation.html
- A slot pins WAL; `max_slot_wal_keep_size` caps that by invalidating the slot. [S] https://pgconfigurator.cybertec-postgresql.com/docs/parameters/max_slot_wal_keep_size Materialize must re-create its source after invalidation, failover or restore. [R] https://materialize.com/docs/ingest-data/postgres/

**Snapshot + stream, exactly.** `CREATE_REPLICATION_SLOT` on a replication connection exports a snapshot "after which all changes" are in the stream. [S] https://www.postgresql.org/docs/current/logicaldecoding-explanation.html The SQL function returns only `(slot_name, lsn)`, no snapshot. [T] Two ways with plain SQL:
- *Wrong*: slot and reads in one repeatable-read transaction. A writer open at that moment made slot creation wait; the snapshot was `750:750:`, the table read as empty, and the stream was empty too: **its row was lost**. [T]
- *Exact*: (1) create the slot, committed; (2) in a repeatable-read transaction, `select pg_current_snapshot()` and read the tables; (3) from the stream, skip each transaction whose xid is visible: `pg_visible_in_snapshot(xid::text::xid8, snap)`. Snapshot rows `{1,2}`, stream `{2,3}`, stream after the filter `{3}`. [T] The stream's xid is 32 bits, so add the epoch. Do not compare LSNs instead: a commit is in the WAL before it is visible. [M]
- Electric does the same, and sends `xmin, xmax, xip_list` to its clients in a `snapshot-end` message. [R] https://unpkg.com/@electric-sql/client@1.5.28/src/types.ts

**MySQL**: `binlog_row_image=minimal` leaves out unchanged columns; `binlog_row_value_options=PARTIAL_JSON` logs JSON deltas, but Debezium has skipped such updates and GoldenGate fails on them. [S] https://dev.mysql.com/blog-archive/efficient-json-replication-in-mysql-8-0/, https://blogs.oracle.com/mysql/heatwave-mysql-solving-missing-updates-for-debezium-cdc Real deltas exist, and consumers do not handle them.

**SQLite session extension** (closest to our algebra). https://www.sqlite.org/sessionintro.html, https://www.sqlite.org/session/rebaser.html
- A *changeset* has old and new values of the changed columns only (31 bytes for one column of a row with a 200-byte text); a *patchset* has no old values (24 bytes). Only a changeset inverts. [T]
- `concat`: update + update = one update; delete + insert of a key = an update; a changeset + its inverse = empty. [T] These are the laws to test ours by.
- Key update = `INSERT` new + `DELETE` old. [T] A table without a primary key is skipped *silently*; so are rows with a null in the key. [T], [S] We must refuse instead.
- Applying checks the old values: changed underneath → `DATA`, row missing → `NOTFOUND`, applied twice → `DATA`. Another column changed underneath → no conflict. [T] The handler answers omit, replace or abort. [S] https://sqlite.org/session/sqlite3changeset_apply.html
- Rebase: after a remote changeset was applied with omit/replace answers, a local one is rewritten to come after it (a local insert that lost under omit becomes an update). [S] Useful for writable replicas only; not for us now.

**MongoDB**: `updateDescription {updatedFields: {"a.b": v}, removedFields: [..], truncatedArrays: [{field, newSize}], disambiguatedPaths}`. Dotted paths are ambiguous (a key `"0"` or an index 0, a key with a dot), so 6.1 had to add `disambiguatedPaths` with components as an array. [S] https://www.mongodb.com/docs/manual/reference/change-events/update/ An opaque resume token per event; resuming fails once the oplog has rolled past it, and needs the same pipeline. [S] https://www.mongodb.com/docs/current/changestreams/

## 2. Document diffs and list order

- **JSON Patch** (RFC 6902): operations on paths; an insert at an index shifts everything above it, so operations must run in order and cannot be merged per element. [S] https://www.rfc-editor.org/rfc/rfc6902 `test` gives optimistic checks. [M]
- **JSON Merge Patch** (RFC 7396): has the document's shape, but `null` means remove, so it fits only documents without explicit nulls. [S] https://datatracker.ietf.org/doc/html/rfc7396 It replaces arrays whole. [M] This is why our nodes need tags (`set`, `in`).
- **jsondiffpatch**: a delta with the value's shape; array deltas have `_t: "a"`, *new* indices as `"2"`, *old* ones as `"_4"`, and moves as `["", to, 3]`; matching needs an `objectHash`, else by position; reversible while old values are kept. [R] https://github.com/benjamine/jsondiffpatch
- **Automerge / Yjs**: a change is columns of operations (run-length, delta) since neighbours are alike. [S] https://automerge.org/automerge-binary-format-spec/ Yjs's columnar v2 is *larger* for one keystroke and much smaller for whole documents. [S] https://discuss.yjs.dev/t/how-efficient-is-updatev2-encoding/1148 Both keep per-element identity and tombstones to merge concurrent writers; we have one writer (the engine) and need neither.
- **Fractional indexing**: 10,000 appends or prepends keep 4-byte keys; repeatedly inserting next to one row grows them to 19, 169 and 1,669 bytes after 100, 1,000 and 10,000 inserts; two writers in one gap make the same key. [T] Figma names length and interleaving as drawbacks. [S] https://www.figma.com/blog/realtime-editing-of-ordered-sequences/ Our order comes from sort keys or offsets, so we do not need it unless a query's order is a hand-made one.
- **FoundationDB tuple encoding**: order-preserving bytes, with null and nested tuples. [S] https://github.com/apple/foundationdb/blob/master/design/tuple.md Has no descending order (we complement the bytes) and no collation. [M]

## 3. Tables and lakes

- **Delta CDF**: rows with `_change_type` (`insert`, `update_preimage`, `update_postimage`, `delete`), `_commit_version`, `_commit_timestamp`; vacuumed with the table, not a permanent history; renames and drops of columns limit it. [S] https://docs.delta.io/delta-change-data-feed/
- **DuckLake** `table_changes`: the same four types plus `snapshot_id` and `rowid`; pre- and postimage share the `rowid`. [S] https://ducklake.select/docs/stable/duckdb/advanced_features/data_change_feed
- **Iceberg v3 lineage**: `_row_id` is inherited (`first_row_id` + position) until a rewrite materializes it; `_last_updated_sequence_number` says when a row last changed. [S] https://mid.mail-archive.com/issues@iceberg.apache.org/msg142787.html With v2 equality deletes the writer never sees the old row, so an update shows as delete + a new `_row_id`; the draft v4 forbids new equality deletes. [S] https://go.mail-archive.com/dev@iceberg.apache.org/msg09270.html, https://iceberg.apache.org/spec Identity costs a read of the old row, everywhere.
- **Hudi**: chooses how much to log: `OP_KEY_ONLY` (reader works out both images), `DATA_BEFORE`, `DATA_BEFORE_AFTER` (default in 1.0). [S] https://hudi.apache.org/docs/basic_configurations

## 4. Streaming engines and sync

- **RisingWave** `StreamChunk`: columns, a visibility bitmap and an `ops` column (Insert, Delete, UpdateDelete, UpdateInsert); an update pair must stay in one chunk. [S] https://risingwavelabs.github.io/risingwave/design/data-model-and-encoding.html Subscriptions return the four ops and `rw_timestamp`, the token to resume from, valid only within `retention`. [R] https://docs.risingwave.com/serve/subscription
- **Flink** `RowKind` `+I -U +U -D`; upsert sources have no `-U`. [S] https://nightlies.apache.org/flink/flink-docs-master/docs/connectors/table/upsert-kafka `TO_CHANGELOG` / `FROM_CHANGELOG` turn a changing table into an append-only one with an `op` column, and back: **our "read raw or accumulated"**, with `op_mapping`, a key for upserts, and a failure on unknown ops. A late, dropped delete has "no recovery path". [R] https://nightlies.apache.org/flink/flink-docs-master/docs/sql/reference/queries/changelog/ When a query's key is not the sink's key, order between keys matters and needs an `ON CONFLICT` choice. [R] https://nightlies.apache.org/flink/flink-docs-master/docs/sql/reference/dml/insert/
- **Materialize** `SUBSCRIBE`: `mz_timestamp`, `mz_diff` (a count), optional `mz_progressed` rows: "without explicit progress messages, it is impossible to distinguish between a stall … and a legitimate period of no updates". `ENVELOPE UPSERT (KEY …)` can report `key_violation`, best effort. [R] https://materialize.com/docs/sql/subscribe/ Resuming with `AS OF` works only inside `RETAIN HISTORY`, else an error. [R] https://materialize.com/docs/serve-results/durable-subscriptions/ Postgres sources require replica identity `full`; a dropped, renamed or retyped column, or a truncate, puts the table in an error state. [R] https://materialize.com/docs/ingest-data/postgres/
- **Feldera**: weighted rows inside (a multiset); outside `{"insert": row}`, `{"delete": row}`, `{"update": partial row with its key}`. [R] https://docs.feldera.com/formats/json Delta and Iceberg sinks get `__feldera_op` and `__feldera_ts`; I found no `__weight` column in its current docs. [R] https://docs.feldera.com/connectors/sinks/delta
- **Electric**: a log per shape, `(handle, offset)` to resume, control messages `up-to-date` and `must-refetch`; `replica=full` adds old values. [S] https://electric-sql.com/docs/api/http
- **Rocicorp Zero**: a *poke* is `pokeStart {pokeID, baseCookie}`, any number of parts, `pokeEnd {cookie}`; it applies as a whole and only onto `baseCookie`; rows are flat `put`, `update {id, merge}`, `del`, `clear`. [R] https://unpkg.com/@rocicorp/zero@1.13.0/out/zero-protocol/src/poke.js Its source protocol has `begin/data/commit` with watermarks, and `add-column` with a *backfill* that later completes. [R] (same package, `zero-cache/src/services/change-source/protocol`) Inside, changes nest as ours do: `ADD node`, `REMOVE node`, `CHILD {relationshipName, change}`, `EDIT node, oldNode`. An edit that changes relationships is split into remove + add, and one row reachable twice in a relationship is reference-counted. [R] https://github.com/rocicorp/mono/blob/main/packages/zql/src/ivm/change.ts
- **CloudEvents**: `source` + `id` unique per event, so consumers may drop duplicates; no order or resuming in the core. [S] https://github.com/cloudevents/spec/blob/main/cloudevents/spec.md An envelope we can be carried in, not a format for changes.

## 5. Delivery: Kafka and exactly-once

- Idempotent producer: producer id + sequence per partition, broker drops duplicates; the id is lost at restart, so fencing old writers needs `transactional.id`. [S] https://cwiki.apache.org/confluence/display/KAFKA/KIP-98+-+Exactly+Once+Delivery+and+Transactional+Messaging
- Transaction markers take offsets: a consumer sees gaps. [R] https://materialize.com/docs/sql/create-sink/kafka/ So does compaction. "Offset = first + index" is therefore false in general.
- Compaction keeps the last message per key; a tombstone is dropped after `delete.retention.ms` (1 day), and a consumer lagging longer misses the delete. [S] https://docs.confluent.io/kafka/design/log_compaction.html
- **Positions in the sink.** Same store, same transaction gives exactly-once. [S] https://doc.akka.io/docs/alpakka-kafka/1.1/consumer.html Kafka Connect sinks do it through `preCommit`. [S] https://cwiki.apache.org/confluence/display/KAFKA/KIP-89:+Allow+sink+connectors+to+decouple+flush+and+offset+commit
- **Two-phase commit** (Flink): pre-commit at the checkpoint, commit after it. Output shows only then (Confluent: about one minute per hop), and a restart slower than the transaction timeout loses data. [S] https://docs.confluent.io/cloud/current/flink/concepts/delivery-guarantees.html, https://issues.apache.org/jira/browse/FLINK-20753
- **Kafka as the sink**: Materialize writes data and a progress topic in one transaction. [R] (link above) Feldera puts its position in every message (`__feldera_position`) and reads the last message of each partition at start; it therefore *cannot write tombstones*, since compaction would remove the message holding the position. [R] https://docs.feldera.com/connectors/sinks/kafka

## 6. Columns for nested changes

- Parquet: definition levels say how deep a path is defined, repetition levels which list restarted. [S] https://parquet.apache.org/docs/file-format/nestedencoding/ Arrow uses offsets and validity per level. [S] https://arrow.apache.org/blog/2022/10/17/arrow-parquet-encoding-part-3/ Neither has a state for *unchanged*: null, empty and unchanged are three facts. [D]
- Variant shredding: each shredded field is a pair `value`, `typed_value`; both null = missing. [S] https://parquet.apache.org/docs/file-format/types/variantshredding/ The same trick gives us "unchanged".
- Every system above puts the op in a column next to flat rows. None I found ships a columnar format for changes *inside* nested lists; the usual answer is one table per level.

# What this means for the design

## (1) Take and leave

| System | Take | Leave |
| --- | --- | --- |
| Debezium | reading and writing its envelope; DBLog chunks for huge tables | whole rows; a string for a missing value; per-table topics |
| pgoutput | `u` as a state of its own; commit as the unit; the xid filter | relying on it for old values |
| SQLite | old values optional and declared; `concat`/`invert` laws; apply that checks | silently skipping keyless tables; rebase |
| MongoDB | path components, never dotted paths | opaque resume tokens only |
| Merge Patch, jsondiffpatch | a tree with the value's shape; splices | null as remove; guessing matches by position |
| Flink, RisingWave, Delta, DuckLake | raw log as rows with an op; both directions as functions | update pairs as two rows that may be separated |
| Materialize | progress messages; snapshot at a position; retention with an explicit error | full-row retractions |
| Zero, Electric | `from` → `to`; start/part/end; handle + must-refetch; backfill of a new field | normalized flat rows on the wire (but see problem 12) |
| Iceberg v3 | hidden element ids where there is no key | |
| Feldera, Materialize sinks | a position in every message, or a progress topic in the transaction | |

The tree itself holds up: Zero's engine has the same shape, and SQLite shows the algebra works. What fails is around it: `at` as the only position, ids for keyless lists, and append compression.

## (2) Problems, each with an example

1. **`at` alone cannot order the stream.** `orders where placed > now() - 1 hour` removes a row when time passes, and no source moved: two different values have the same `at`. *Give the stream its own sequence number `n` and an id `stream`; `at` stays, for checkpoints and people. A clock is then a source with a position.*
2. **`at` alone cannot detect a gap or a repeat.** The replica is at `{0: 1230}`, and a message brings it to `{0: 1238}`: was 1234 missed? `append` and `in` are not idempotent. *`n` must be the replica's `n` + 1 (Zero's `baseCookie`).*
3. **Another run batches differently.** Run A emitted states at `{0:100, 1:50}` and `{0:200, 1:50}`; after a restart run B passes `{0:150, 1:70}`. A replica at `{0:200, 1:50}` matches no state of B: positions of several partitions are only partly ordered. *Either the checkpoint keeps the batch boundaries and replays them, or `stream` changes and the replica gets a new snapshot. A sink with positions has the same problem: restore the checkpoint that matches the sink, or keep the checkpoint in the sink's transaction.*
4. **Many partitions.** `at` for 1,000 partitions is 15.9 kB in every message [T]. *Send only positions that moved; the snapshot has all of them.*
5. **Key updates.** `update orders set id = 2 where id = 1`: remove 1 + insert 2 in one message is right for the algebra. Debezium splits it over two messages, perhaps in two partitions, so a replica can briefly have neither or both; our reader should join them by the headers.
6. **Unchanged TOAST.** In an update, leaving the field out is exact: a tree does this better than Debezium. It is *not* exact for (a) the raw log, where `after.note` has no value, (b) the key update in 5, (c) a filter or aggregate that reads the field. *(a) an NQL error value, `not sent: the table's replica identity is default`, never null; (b, c) keep the source's rows in the engine's state, or require `full`, and say which at `open`.*
7. **Old values.** `sum(total)` needs the old `total`; default replica identity does not send it. So every keyed source needs its rows in state, or `full`. *The header says `old: true/false`; only with it does a change invert without the value.*
8. **Snapshot over the stream.** See the lost row in section 1. Use the xid filter. For sources without one (Debezium topics, MySQL without a lock), overlap is harmless only for changes that set whole elements by key; `append` and `sum` would count twice.
9. **Transactions over several sources.** Order 7 and its lines, in two tables: one pgoutput transaction, so one message over `{orders, lines}`, which is atomic. The same through Debezium topics is two positions, and a join shows an order without lines. *Be honest: atomic per source transaction only where the source orders by commit; else eventual. Buffering until `END` counts match can come later.*
10. **Lists with no key.** `tags: ["a","b","b"]` → `["b","b"]`. By index this is `0: set "b"`, `2: remove`; one insert at the front of 10,000 elements changes every index. Ids by index also differ before and after the change. *A list without a key has no `each`: use `splice [[start, removed, [new…]]]` in old indices, or `set`. A top-level keyless table is a multiset: use the whole row as id with a count, or a hidden row id. Do not default silently to the index.*
11. **Duplicate ids.** `customers.orders.product` flattened: product 5 occurs under two orders, and removing one must keep the other (Zero counts references). *An element's id after `flatten` is (outer id, inner id).*
12. **Fan-out.** `orders.{id, customer}` with customer 7 on 10,000 orders: renaming the customer is 10,000 nested updates. Zero avoids it by sending flat rows and nesting at the client. *Accept, measure, compress. Do not put sharing into the format.*
13. **Wide changes.** `truncate`; `rank` after an insert at the top; a changed threshold. *Allow `set` when it is smaller than the tree, `cut` for a range of ids, and parts: `more: true` until the last, applied as a whole.*
14. **Retention.** Kafka drops offsets below 1,000. Did the value change? If the value is the log's present content, `count(clicks)` falls and every retained window sends removals. If it is all that ever was, a rebuild from scratch gives another answer. *A decision for the owner. I would say: retention is not a change, the header records the first offset, and a rebuild that starts later is a new `stream`.*
15. **Append compression.** "First offset and rows" fails on a transactional or compacted topic, whose offsets have gaps. *`append [first, rows]` only when dense, else `append [[ids…], rows]`; and one range per partition.*
16. **Compaction.** Kafka keeps the last message per key: `7: insert {…}` then `7: total = 41` compacts to just the total. *Trees must not go to a compacted topic; an upsert sink writes whole elements.* In our own log, compacting is composing: messages 5 to 9 become one that applies only at 4, so a replica at 7 needs the originals or a snapshot.
17. **Reading the log raw.** After composing, the raw list is shorter although the value is the same. *Raw reading is a different source with its own promise (every change, or per position), not a view of the same bytes. Flink also makes it two explicit functions.*
18. **Schema changes.** The added column in section 1 reaches old rows with no event. *A new `type` in the stream: an added optional field may continue, with a backfill message; anything else (drop, rename, retype) starts a new `stream`.* A checkpoint likewise names the plan it belongs to: `group` state of the old query is no state of the new one.
19. **Tombstones.** A consumer off for two days, with `delete.retention.ms` of one, keeps deleted rows forever. *A reader of a compacted topic whose saved position is older than that must start over and remove what it did not see again.*
20. **`dynamic`.** Three cases Merge Patch confuses: key set to null, key removed, key unchanged. Also `{a, b}` with `a` removed and added again is `{b, a}`; `Value` compares `Object`s in order, `ValueKey` does not. *Added keys go last; compare without order.* In JSON a `dynamic` date or decimal turns into text or a float: *tag those scalars, `{"$date": "2026-01-01"}`, and escape real keys that start with `$`.*
21. **Null and errors.** `in` on an optional struct that is null must fail, not create it; `set` to an error value needs an encoding too (`{"error": "…"}` in place of `set`).
22. **Two engines at once.** An old process wakes up and writes to the sink after its replacement. Positions in the transaction do not stop it if it writes first. *`update positions set at = new, … where stream = … and n = old`; 0 rows changed: stop.*
23. **Places.** `sort(orders, -total)`: `total` is in the element, so a place repeats it, in bytes no other client can compute. *The header gives the order (`["-total", "id"]`) and no place is sent; a move is just the field's change. An explicit place is sent only when the sort key is not in the element.* A place needs the id at its end, or ties are unordered.

## (3) JSON-lines format

```
{"nql":1,"stream":"9f2c","type":"list(struct(id: int, …))","keys":{"":["id"],"lines":["sku"]},"order":{"":["-total","id"]},"old":false}
{"n":40,"at":{"orders":"0/16E9A00"},"set":[…rows…],"more":true}      the snapshot; the last part has no "more"
{"n":41,"at":{…moved positions…},"change":C}                          applies to 40 only
{"n":41,"at":{…}}                                                     progress: nothing changed; also the heartbeat
{"stream":"77aa","restart":"the slot was lost"}                       drop the value; a header and snapshot follow
```
A position is the *next* one to read. `C`, one key each, absent = unchanged:
`{"set":V}` · `{"in":{field: C}}` (struct, or `dynamic` object) · `{"each":[[id, C, place?]]}` · `{"append":[first,[V]]}` · `{"cut":[from,to]}` · `{"splice":[[start,removed,[V]]]}`;
in `each` also `{"add":V}` and `{"del":true}` (also for an object's key). `add` on a present id or `in` on an absent one is an error, as in SQLite. With `old`, `set` is `[old, new]` and `del` has the value.

Compose: `set` then C = `set(C applied)`; `in`/`each` go key by key; `add` then `del` = nothing; `del` then `add` = `set`; `append`s join. Laws to test: `apply(compose(a,b), v) = apply(b, apply(a, v))`; `compose(c, invert(c, v)) = none`.

Data: order `{"id":7,"customer":"ann","total":32.5,"note":"leave at the door","lines":[{"sku":"a1","qty":2,"price":10.0},{"sku":"b7","qty":1,"price":12.5}],"meta":{"src":"web","utm":{"campaign":"xmas","medium":"mail"},"flags":["gift"]}}` and a second order. Each line below was applied in a prototype and gave the expected value [T].

```
1 append   {"n":41,"at":{"clicks":{"0":1238}},"change":{"append":[1235,[{"id":1235,"customer":"ann","total":10.0},{"id":1236,"customer":"ann","total":11.0},{"id":1237,"customer":"ann","total":12.0}]]}}
2 deep     {"n":42,"at":{"orders":"0/16E9A18"},"change":{"each":[[7,{"in":{"lines":{"each":[["b7",{"in":{"qty":{"set":3}}}]]}}}]]}}
3 move     {"n":43,"at":{"orders":"0/16E9A40"},"change":{"each":[[7,{"in":{"total":{"set":41.0}}}]]}}          (ordered by -total; an explicit place would be [7,C,[-41.0,7]])
4 delete   {"n":44,"at":{"orders":"0/16E9A68"},"change":{"each":[[7,{"del":true}]]}}
5 dynamic  {"n":45,"at":{"orders":"0/16E9A90"},"change":{"each":[[7,{"in":{"meta":{"in":{"src":{"del":true},"utm":{"in":{"campaign":{"set":"ny"}}},"flags":{"splice":[[1,0,["rush"]]]}}}}}]]}}
```

Bytes [T]. The Debezium events are ones I built (payload only: no `schema` block, no Kafka key; the order as one row with JSON columns), not captured ones; 284 bytes of each are `source`.

| | tree | Debezium, `before` full | Debezium, default identity |
| --- | --- | --- | --- |
| 1 append 3 rows | 190 | 1,386 (3 events) | 1,386 |
| 2 one deep field | 120 | 863 | 644 |
| 3 move | 90 | 863 | 644 |
| 4 delete | 73 | 644 | 429 |
| 5 dynamic field | 179 | 856 | 637 |
| 1,000 × case 2, one message | 65,939 (zstd 1,912) | 869,355 (zstd 14,911) | |

## (4) Columnar layout

One table per list level. A row is one changed element: `parent` (row number in the table above), `id`, `op` (add, set, in, del), and per field an `is_set` bit and a value column. `is_set` false = unchanged; true with a null value = set to null. Structs flatten into their fields. A `dynamic` field is a column of the JSON change text. `at` and `n` are the batch's metadata. An `append` is a table with `op` = add throughout, so constant columns.

The change: order 7 gets `total` 30.0, `note` null, `b7.qty` 3 and loses line `a1`; order 8 is deleted; order 9 is added with one line.

```
orders:  row parent id op  | customer      | total       | note        lines:  parent id op  | qty        | price
         0   0      7  in  | –             | set 30.0    | set null            0      b7 in  | set 3      | –
         1   0      8  del | –             | –           | –                   0      a1 del | –          | –
         2   0      9  add | set "cy"      | set 5.0     | set null            2      k1 add | set 1      | set 5.0
```
Applying these tables gives the same value as applying the tree [T]. Why this and not Dremel levels: a deep change touches one row in one table, tables without rows are left out, and it maps to Arrow with no new encoding. For lists without keys, `id` is the old index and `op` may repeat.
**It is not smaller:** 1,000 × case 2 is 5,696 bytes as Arrow IPC with zstd and 8,902 as Parquet, against 1,912 for the JSON tree with zstd [T] (very regular data; Yjs v2 has the same shape of result). Its gain would be not parsing, which I did not measure. *So: JSON lines + zstd first; columns later, inside the engine.*

## (5) Mapping

| NQL change (top-level list with a key) | Debezium | pgoutput | Kafka upsert topic |
| --- | --- | --- | --- |
| `append`, `each … add` | `c` (`r` in a snapshot) | `I` | key, whole row |
| `each … in` / `set` | `u` | `U` | key, whole row |
| `each … del` | `d`, then a tombstone | `D` | key, null |
| key change = `del` + `add` | `d` + `c`, linked by headers | `U` with `K` and `N` | null for the old key, row for the new |
| `set` of the whole list | `t`, then `c`… | `T`, then `I`… | null for *every* old key: must be known |
| `cut` | one `d` per row | one `D` per row | one null per key, or topic retention |
| one message, many elements | `transaction` block + `END` counts | `B` … `C` | a Kafka transaction; readers do not see its bounds |
| `n`, `stream` | none (`source.lsn`, `txId`) | LSN, slot | header, as Feldera does |
| `in` below the row | none: whole column | none: whole column | none |

What each direction loses:
- **NQL → Debezium**: which nested part changed; places. Needs the old and new row, so the sink keeps or is given state. **Debezium → NQL**: nothing for whole rows, but nested changes must be diffed out of `before`/`after` or our state; atomicity over tables unless `END` is used; missing TOAST becomes "not sent".
- **NQL → pgoutput**: not a target; write SQL (`insert … on conflict`, `delete`) with positions in one transaction. **pgoutput → NQL**: old values unless `full`; unchanged TOAST; DDL; what happened to old rows when a column is added.
- **NQL → upsert topic**: old values, insert or update, transactions, nested changes, order between keys (partitions). Exactly-once positions conflict with tombstones. **Upsert topic → NQL**: the first value of a key cannot be told from an update without state; after compaction the history is gone and only the final value is right; deletes can be missed (problem 19).

## Not answered here

- Debezium's current reference pages, pgoutput streaming of large open transactions (protocol 2+), MongoDB event splitting, KIP-98 details: not opened (blocked sites).
- Not measured: cost of repeated peeks with a far-behind `restart_lsn`; JSON against Arrow decode speed; diffing a large `dynamic` value.
- For the owner: does retention change a log's value (14)? Must a list have a key to be watched, or do we give hidden ids (10)?
