# Streaming: semantics and user experience in other systems

Research of 2026-12-26 for the streaming spike ([STREAMING_PLAN.md](../STREAMING_PLAN.md)). How sources were read: **[X1]** is a page or source file read in the project's own repository (current `master`/`main`, so some features are newer than the last release); **(S)** is only a search engine's excerpt of the page named; **(M)** is from memory, unchecked. Marked **→** are conclusions of mine. Queries marked ✓ were run with today's `nq`, as one run over files.

## 0. The findings that matter
1. **The leaning design exists, nearly point for point: Feldera.** `LATENESS` on a table column; late rows dropped at the table, whichever views read it; windows by `GROUP BY TIMESTAMP_TRUNC(ts, DAY)`, closed because the function is monotone; views kept current by default; `emit_final` on a view, refused at compile time when no bound is found [D1]. Its `emit_final` is still marked experimental and "may be removed" [D2].
2. **Systems split on late rows.** Dropped at the source: Feldera, RisingWave. Per window: Beam, Flink, Spark, ksqlDB. Arroyo does both: a tumbling window skips rows whose window has closed, a session drops every row under the watermark.
3. **The plan's rule gives late rows one meaning, but it drops rows from queries that never needed time** (2.1), and one run over the same file counts them, so "one meaning" fails unless a single run drops them too (2.2).
4. **Event time alone cannot do absence alerts or quiet sources.** Everyone adds a wall clock somewhere: an idle timeout, `mz_now()`, `NOW()`. NQL can have it as a *source* named in nq.yaml, with no `now()` in the language (2.5).

## 1. The systems
### Beam / the Dataflow model
- Four questions: *what* is computed, *where* in event time (windows), *when* output appears (watermark and triggers), *how* later outputs relate to earlier ones (discarding, accumulating) [B1]. The paper's third mode, accumulating **and retracting**, is not among Beam's documented modes [B1]; the paper itself I know only from (M).
- Default: a window fires once, late data is discarded: allowed lateness is 0. With lateness set, each late row fires the window again [B1]. The drop is **per window**: a row is put in its windows, then dropped only from those that expired, counted in `droppedDueToLateness` [B2].
- Beam YAML declares windows as *configuration* beside a transform: `windowing: {type: fixed, size: 60s}`, and SQL grouping under it is silently per window [B3]. → A warning: the same query text means something else in another place.
- → Take the four questions as a checklist: NQL answers *what* and *where* in the query, *when* and *how* on the view.

### Flink
- **Changelog modes.** Every operator gives and accepts some of `+I -U +U -D`; the planner infers them backward from the sink. The famous failure is `"$sink doesn't support consuming update changes which is produced by node GroupAggregate(…)"` [F1]: it names plan nodes, not the query or a fix. Users are told to use `upsert-kafka` (S: ververica.com/blog/flink-sql-secrets-mastering-the-art-of-changelog-events), where a key overwrites and a null value deletes [F2].
- **Conversions in the query.** `TO_CHANGELOG`/`FROM_CHANGELOG` make operations a column and back; `TO_APPEND` drops deletes, "deliberately lossy". It also exists to *assert* append-only where the planner cannot see it (a deduplication over all columns) [F3]. → A finality analysis that is too weak makes users reach for an unsafe override.
- **Windows** are table functions: `TUMBLE HOP CUMULATE SESSION` add `window_start, window_end, window_time`; `CUMULATE` is there for early results. `SESSION` is not supported in batch [F4]. Window aggregates have no early or late firing: a row of an emitted window is dropped and counted in `numLateRecordsDropped` [F5]. Top-N and deduplication work only when the `ROW_NUMBER()` pattern is "followed exactly" [F6]; newer docs add `DEDUPLICATE(…, keep, sequence_by, state_ttl)` [F6].
- **Watermarks** are in the table's DDL. An operator's is the least of its inputs'. An idle partition holds it back; the cure is an idle timeout, to be set by the user [F7, F8]. If *all* inputs are idle it still does not advance (S: docs.confluent.io/cloud/current/flink/concepts/timely-stream-processing.html). Readers with no partition stalled it too (S: FLINK-32414). *Alignment* pauses the fast source, since otherwise its rows pile up in state [F7]. A null event time fails the job [F9].
- **Temporal join** `FOR SYSTEM_TIME AS OF o.ts` waits for both watermarks, so a rates table that rarely changes stalls it. The new `LATERAL SNAPSHOT` join avoids that by using the version *now*, and is documented as non-deterministic [F10]. `EARLY_FIRE` on an outer interval join gives the unmatched row early and corrects it later [F10].
- **Process table functions**: user code over a partitioned table with state and timers. Late rows are handed to the function like others, except that `ORDER BY` input drops them [F11]. → Lateness is each operator's business: hard to predict for a whole query.
- **State.** Joins and ungrouped aggregates grow for ever; `table.exec.state.ttl` forgets keys, and then results are wrong without a word: "often a necessary compromise" [F12, F13]. A changed query may not map to its old state; the advice is to replay history [F12]. 2.x puts state in object storage (ForSt), still experimental [F14]: size stops mattering for recovery, not for the bill.
- **Materialized tables**: `FRESHNESS = INTERVAL '10' SECOND` is a target, not a guarantee, and chooses a streaming job or a scheduled batch job. On a change of query the new job starts without state, with "temporary data duplication or loss" [F15].

### Spark Structured Streaming
- The result is the batch query over an unbounded table. **Output mode is an argument of the writer**: `append` (only rows that will never change), `update`, `complete`; unsupported pairs are refused [K1]. → The closest precedent for `final:` on the view.
- `withWatermark("ts", "10 minutes")` is in the *query*, must name the grouped column and precede the aggregation. The guarantee is one-way: rows within the delay are kept, later ones "may or may not" be [K1]. A window's rows are compared by window *end*, others by their time [K2].
- "`withWatermark` on a non-streaming Dataset is no-op" [K1], so batch and streaming differ exactly on late rows.
- One **global** watermark, by default the least of the inputs; `max` "aggressively" drops rows of slow streams [K1]. It moves at batch ends and needs new data, so outer-join results wait while either side is quiet [K1]. Session windows are refused in update mode [K1].
- Changing a stateful operation between restarts is not allowed [K1]. `transformWithState` (4.0) is the way out: timers, typed state, TTL [K3]. Real-time mode (4.1) gives rows in milliseconds, but watermarks still move only between its 5-minute batches [K4].
- Good: `dropDuplicatesWithinWatermark` [K1]; `lastProgress` reports `numRowsDroppedByWatermark` [K5].

### RisingWave
- Kept current by default, "consistency between materialized views and base tables"; `EMIT ON WINDOW CLOSE` on the *view* gives final rows and needs a watermark on the source [R1]. `SESSION` works only in batch and with window close [R2].
- `WATERMARK FOR ts AS ts - INTERVAL '5' SECOND` is on the source, and is a **filter**: "all later rows with event time less than the watermark will be filtered", null times too. A quiet reader adopts the *greatest* watermark of the others, so it does not stall, and may drop more [R3]. → A row's fate depends on which partition was ahead.
- An append-only sink over a changing view fails, and the message offers `force_append_only='true'`, which drops deletes [R4]. → An error should not advertise the option that makes the output wrong.
- Temporal filters `ts > NOW() - INTERVAL '1 hour'` retract rows as time passes; only some shapes are accepted; with `DATE_TRUNC` all expire at once [R5].

### Materialize
- No watermarks. Input has the time it *arrived* at; a result is exact at that virtual time, strict serializable by default [M1]. Event-time windows are temporal filters: `WHERE mz_now() <= event_ts + INTERVAL '5min'` [M2]. A row too late "is excluded from processing altogether", the grace period is up to the filter [M2]. "Once per window at its end" takes three filters [M2].
- `SUBSCRIBE` gives `mz_timestamp, mz_diff, row…`, a snapshot first (`SNAPSHOT = false` leaves it out), and with `PROGRESS` rows that say "nothing more before *t*" [M3]. → Take all three for `-t changes`; without progress rows a reader cannot tell quiet from stuck.

### Feldera
- "LATENESS does not affect the output" if the annotation is true, "does NOT delay computation", and "is NOT time-to-live"; rows that violate it are discarded [D1]. Late rows can be read in an error view [D3]. It is a soft bound: checked per chunk of input, so a late row may slip in [D1].
- `append_only` on a table lets `MAX` keep one value [D1]. On a table with a primary key, an update to a row older than the bound is itself late, so old records "can never be updated or deleted" [D1].
- `NOW()` moves by steps (1 s by default) and is the only thing that gives output without input [D4, D1]. A one-row view that can only grow, such as `MAX(ts)`, serves as a **virtual clock** [D2].
- **Unbounded-state warnings** at compile time, with a source position; `expected_size` on a dimension table silences them truthfully [D2].
- Kafka partitions are merged by timestamp on request (`synchronize_partitions`); one row stamped far in the future blocks its partition [D5].

### Others
- **Arroyo**: two semantics, named so: windowed queries wait for the watermark, all others update, with state forgotten after a **day** by default [A1]. Idle timeout on by default, 30 s [A2]. Late events are dropped [A3]; the code compares a tumbling window's start and a session's *row* [A4].
- **ksqlDB**: `EMIT CHANGES` / `EMIT FINAL` in every push query; `FINAL` only for windowed aggregates; grace per window or join, default 24 h, "a huge amount of disk usage" [Q1, Q2]. → The dialect to avoid: the output mode is in the query's text, so a query cannot be tested as a plain one.
- **Bytewax** (M): a Python dataflow; late items come out as a stream of their own. **Pathway**: ordinary table code, with `delay`, `cutoff`, `keep_results` as a *behaviour* argument of windows and joins [P1].
- **Snowflake**: streams are offsets into a table's history that go *stale* unless read within the retention, and are then recreated, losing what was not read (S: docs.snowflake.com/en/user-guide/streams-manage). Dynamic tables: a query and `TARGET_LAG` (at least 60 s, best effort) or `DOWNSTREAM`; an unsupported construct quietly becomes a full recomputation (S: docs.snowflake.com/en/user-guide/dynamic-tables-target-lag). → Say which nodes recompute.
- **Databricks**: `AUTO CDC INTO … KEYS (id) SEQUENCE BY ts` with SCD type 1 or 2 orders changes itself and keeps tombstones for deletes that come early (S: docs.databricks.com/en/dlt/cdc.html). → "Which column orders the changes" is a source fact in configuration, as here.
- **dbt**: the nearest to nq.yaml. `event_time` is a property of the *source model*; a microbatch model adds `begin`, `batch_size` and `lookback: 1` (batches run again for late rows), and upstream models are filtered for it, so the query is written for one batch [T1]. Before that, `{% if is_incremental() %}` made two queries in one, and a change of logic needs `--full-refresh`, which users must remember [T2]. For dynamic tables, `on_configuration_change: apply | continue | fail` [T3]. → Take that setting's idea.

### On the command line
- `jq` takes values as they come, so `tail -f x | jq .level` just works; in a pipe it needs `--unbuffered`. `--stream` is something else: path/leaf events for huge documents [J1]. Users mix the two up (M). An aggregate needs `-n 'reduce inputs …'`, and prints nothing until the end (M).
- `kcat`: `-C -t topic -f 'Topic %t[%p], offset: %o: %s\n'`, reads and writes in a pipe [J2]; `-e` stops at the end of the topic, `-o -10` starts ten back, `-u` unbuffered (M; `-u` in its help). → "Stop when caught up" (`-e`) is wanted for tests and cron.
- `duckdb`: excellent one-off SQL on files; no follow mode (M). `cat x | duckdb -c "… read_json('/dev/stdin')"` waits for the end (M).
- **Redpanda Connect** YAML: `input:`, `buffer:`, `pipeline: processors:`, `output:`, one file per stream. A window is a *buffer* on the system clock, `system_window: {timestamp_mapping: root = this.created_at, size: 1h, allowed_lateness: …}`; grouping and counting are then hand-written per batch [J3]. → Pleasant for wiring, painful as soon as logic lives in it: keep nq.yaml to facts about sources and outputs.

### What users complain about
| Complaint | Where | What nq can do |
| --- | --- | --- |
| No output, no error: the watermark stands still | Flink above all, Spark joins, any join with a quiet side | say it: `per_minute waits for clicks partition 3, last row 14 min ago` |
| Late rows vanish | all; counters exist, few look | print a count, `late:` sink, refuse to guess a lateness |
| State grows | joins and groups without time | static report before running, a size per node while running |
| TTL quietly makes results wrong | Flink, Arroyo's default day | no TTL. A bound comes from the query or a source fact |
| A changed job loses its state | Flink SQL, Spark, dbt | recognise the change, say what must be read again, ask |
| "doesn't support consuming update changes" | Flink; RisingWave alike | name the part of the *query* and the source fact missing |
| Two results that disagree | a minute view and a day view with their own lateness | one set of rows per source: the argument for the plan's rule |

## 2. What this means for the design
### 2.0 Take and leave

| System | Take | Leave |
| --- | --- | --- |
| Beam | the four questions; counting what is dropped | triggers, panes, windowing outside the query |
| Flink | per-source watermarks with idleness and alignment; `EXPLAIN` with changelog mode and advice | modes in users' faces, TTL, exact patterns, window functions of tables |
| Spark | output mode at the sink, checked first; duplicates bounded by lateness | watermark in the query, one global watermark, no-op in batch |
| RisingWave | default current, final as an option of the view; watermark at the source | greatest watermark for idle readers; `force_append_only` |
| Materialize | changes with a time, a diff and progress; `EXPLAIN ANALYZE MEMORY` per node | hand-written finality by three filters |
| Feldera | nearly all: monotone functions, waterlines, clock as data, unbounded-state warnings | the soft bound; naming the column in `emit_final` when it can be derived |
| dbt, Snowflake | `event_time` as a source fact; freshness as a target; `on_configuration_change` | templates; silent fall back to recomputing |

The core is confirmed: one meaning, windows as keys, facts at the source, `final` on the view. The rest of this chapter is what does not hold yet.

### 2.1 Late at the source, or late per window
One topic `clicks`, `lateness: 30s`, the latest row seen has `ts` 10:05:00, so the watermark is 10:04:30. A row with `ts` 10:04:10 arrives.

| Query | Flink, Beam, Spark (30 s) | Feldera, RisingWave, the plan |
| --- | --- | --- |
| per minute | counted: minute 10:04 is open until 10:05:00 | dropped |
| per day | counted: the day is open for hours | dropped |
| `group(clicks, by: {user}).{user, n: count(value)}`, no time in it | counted (nothing is ever late in a global window [F16]; no watermark needed) | dropped |

- *For the plan's rule*: the minutes add up to the day; a view's result does not change because another query reads the source; the query has a plain meaning over "the source's rows", which can be tested. Per window, a row is in one view and not in another, and nobody can write down the input that gives both.
- *Against*: the third row of the table. A user sets `lateness: 30s` for a fast alert and loses clicks from a total that never waits for anything.
- **→ Recommendation: keep it at the source, and make a long lateness cheap.** As in Feldera, lateness delays only *final* rows, never current ones [D1]. So the guide should say: set it to the longest delay you believe in (hours), not to the latency you want. Without `lateness` nothing is late and nothing becomes final; never default it. Who needs two tolerances names two sources over one topic, and the two meanings are visible:
  ```yaml
  clicks:      {package: kafka, topic: clicks, event_time: ts, lateness: 1d}
  clicks_fast: {package: kafka, topic: clicks, event_time: ts, lateness: 30s}     # for alerts
  ```

### 2.2 One run and following disagree
Rows in the order they arrived: 10:00:50, 10:02:00, 10:00:55. With `lateness: 30s` the last is late, so `nq run` counts 1 for minute 10:00 and `nq QUERY` over the same file counts 2. That is Spark's gap [K1], and it breaks the oracle. Options: (a) a source with `lateness` drops late rows in a single run too, wherever its rows have an arrival order (lines, offsets); (b) the difference is documented. **→ (a)**, as the only one that keeps "one meaning". For a table or a Parquet file there is no arrival order, so `lateness` there should be refused.

It also needs an exact definition, or the result depends on how input was chunked (Feldera's soft bound, Spark's "may or may not"). **→ Decide row by row, against the row's *own partition's* watermark.** That is a function of the partition's log, so a replay decides the same. It is sound for closing: an admitted row is at or after its own partition's watermark, which is at or after the least of them.

### 2.3 Several partitions, and one bad row
- Catching up on a day of data, partition 0 is read to the end while partition 1 is at the start. Judged against the source's greatest time, all of partition 1 would be late; per partition none is, but a day of open minutes is kept. **→ Read the partition that is furthest behind first**, always: Flink's alignment and Feldera's `synchronize_partitions` as behaviour, not as an option. The same between two sources of one join.
- A row stamped 2099 moves the watermark there and every later row is late. Feldera documents the pitfall [D5]; others say little. **→ `max_ahead: 1h`**: a row further ahead of the clock than this is set aside like a late one. This reads the clock, so what was decided must be stored with the position.
- A null `event_time`: Flink fails, RisingWave drops, Feldera never finalises [F9, R3, D1]. **→ Treat as late, counted apart**; or require the field to be not optional, which NQL's types can check: simplest.

### 2.4 Idle sources
`clicks` has 4 partitions, one gets no rows at night: nothing becomes final until morning, although three are busy. An idle timeout is needed. It has a price: the quiet partition's rows that come after the timeout may be older than what was closed, and *when* it timed out is wall-clock time, so a replay can differ. **→ `idle: 1m`, a source option, off by default, and announced:** `nq run` prints that a view waits, for which partition, since when, and names the option. It must count only after the source has caught up (the plan's `Commit::caught_up`), or replaying yesterday would drop everything. After a timeout, rows are judged against the least of the active partitions, and the timeout is recorded in the state, so a restart decides alike. When *every* partition is quiet, Flink's watermark stops, so the last window of the day never closes. **→ Then let the watermark follow the clock, less the lateness**, until a row comes: this is what closes that window, and what a source of one partition needs. It is a guess (a broken producer looks the same), which is why `idle` must be asked for.

### 2.5 Processing time and "now"
- `orders[ts > now - 7 days]` and "sessions open at this moment" are real needs, and every system here ended up with a clock. But [PACKAGES_LANGUAGE.md](../PACKAGES_LANGUAGE.md) says a query reads nothing but its sources. **→ Make the clock a source:**
  ```yaml
  sources: {now: {package: clock, every: 1s}}
  ```
  `orders[ts > add_seconds(now, -604800)]` is then an ordinary query over a value that only grows, so a row that leaves never returns and can be dropped. A test gives another `now`. One run reads it once. Feldera's virtual clocks are the precedent [D2]. `explain` must say what each tick touches: `add_seconds(now, …)` in an output field changes every row every second [D4].
- *Arrival time* is a field the source stamps (Kafka's record timestamp), and may be the `event_time`: then `lateness: 0s` is right within a partition and windows are "by arrival".
- **Absence.** "No heartbeat for 5 minutes" never fires from event time if the heartbeats stop, since they were what moved the watermark. With `idle` as above it does, for a final alert; with `now` it is an ordinary query (3, last row). It gives a changing result, not a final one, since the heartbeat may still arrive late. That is honest, and the user should be told so.

### 2.6 `final` needs more than a monotone key
Each of these is a query a user would expect to work, or not to:

1. `group(clicks, by: {user, h: hour(ts)})` ✓ looks like an hourly window and never closes: 10 o'clock comes again tomorrow. The error should say so: `hour(ts) is the same every day; truncate(ts, "hour") is not`. Likewise `weekday`, `month`.
2. Five-minute windows cannot be written: `truncate(ts, "5 minutes")` is an unknown unit, and `epoch(ts) / 300` gives a float with one group per second. **→ `truncate` needs a multiple.** This is the most common window there is.
3. `truncate` in a local time zone is not monotone when clocks go back (02:59 → 02:00). In UTC, as now, it is. Whoever adds a zone must bucket the instant.
4. **Enrichment by a table that can change.** `group(clicks, …).{minute, country: countries[code = …]}` with `countries` in Postgres: by the definition no row is ever final. Flink has a special join for this [F10]. Strictly refusing makes `final: true` useless with any dimension table. **→ A source fact, `changes: false`** ("read once; restart to see changes"), named in the error.
5. **First of a growing list.** `group(clicks, by: {id}).(value[0])` ✓ over one log is final as soon as a row exists, as rows only come at the end, with no time bound at all (over several partitions it is not: the plan's place is (partition, offset), so a later row can come first); Flink's `keep => 'first'` is insert-only for that reason [F6]. A rule that only knows "the group is closed" refuses it. "Final early" is a second rule, for `[0]`, `[:n]`, `any` once true.
6. **An event time with changes.** `event_time: created_at, lateness: 1h` on `shop.orders`: an order refunded the next day is an update to a late row. Feldera ignores such an update [D1], which is wrong for `sum(orders.total)`. **→ Refuse `lateness` on a source whose rows can change**; a log of its changes can have it.
7. **One bound frees one side.** `shipments[order_id = o.id and ts < o.ts + 24h]` closes each order's list, but without `ts >= o.ts` a shipment can match an order still to come, so shipments are kept for ever. Final output, growing memory: `explain` reports the two separately.
8. The watermark is moved by rows, not by a clock: "final 30 s after its minute ends" in the plan's `explain` should read "when a row 30 s past its end arrives". Users wait for an answer that needs one more row.
9. `final: true` over the end of a file: a finished input closes everything (as a bounded source does in Flink [F10]). A stopped `--follow` must *not*: stopping is not the end of the data.

### 2.7 Hopping windows and sessions
- **Hopping** is expansion, then `group`, and can be written today ✓ (table below), but the closing rule must follow event time through `flatten`: each window start is a monotone function of `ts`, so the least still possible is known. A function that returns the list, `windows(ts, size, every)`, declares that once and is plain NQL.
- **Sessions** need a function of a whole list, `sessions(xs, at: ts, gap: …)`, giving lists of rows; final when the watermark passes the last row plus `gap`. While open, a row can join two sessions, so ids are not stable: Spark and RisingWave refuse anything but final output [K1, R2]. NQL's changes can say "two removed, one inserted"; take as id the session's first row. A user who never pauses keeps a session open for ever: Arroyo caps it at 24 h [A5]. → No cap; `explain` says "not bounded: a session lasts while rows come".

### 2.8 Duplicates
"Delivered twice" is not business logic; it is a fact of an at-least-once source. **→ `unique: id` beside `lateness`.** Two copies have the same `ts`; a copy older than the watermark is late anyway; so the ids to remember are those at or after the least watermark of the partitions: exact, bounded, and no query mentions it. Where copies differ in `ts` (a producer that stamps on retry), it needs a time of its own, `unique: {id: id, within: 1h}`, and a copy two hours later counts twice; Spark says the same of its version [K1]. In a query, `group(clicks, by: {id, day: ts::date}).(value[0])` ✓ bounds the state too, but counts a re-stamped copy twice across midnight.

### 2.9 Smaller points
- **How often** is missing from the plan's view options. "At most every 10 s" is what dashboards and databases want, and is neither `final` nor every change: Beam's processing-time trigger, `FRESHNESS`, `TARGET_LAG`. → `every: 10s` on a view: changes of the interval merged into one.
- **`final: false` to something that cannot take a change** (NDJSON, a plain topic) must be refused as Flink does, in the query's words, offering three things that are each correct: `final: true`, a keyed target, `-t changes`. Never "drop the deletes".
- **A changed query or fact.** A new `lateness`, `unique` or query makes stored state another query's. Compare, say what must be read again ("clicks from 09:00; the topic still has it"), and do it only with `--rebuild`; rows already given as final must not be given twice.

## 3. Eight problems, side by side
SQL is shortened. NQL's text would be the same for one run; `{…}` after it is configuration. Queries marked ✓ ran on small files; `windows` and `sessions` do not exist.

| Problem | Others | NQL |
| --- | --- | --- |
| **Tumbling** | Flink `FROM TUMBLE(TABLE clicks, DESCRIPTOR(ts), INTERVAL '1' MINUTE) GROUP BY window_start, window_end, user`; Spark `.withWatermark(…).groupBy(window("ts","1 minute"),"user")`; ksqlDB `WINDOW TUMBLING (SIZE 1 MINUTE, GRACE PERIOD …) … EMIT FINAL`; Feldera `GROUP BY TIMESTAMP_TRUNC(ts, MINUTE)`; Materialize `date_bin` and three filters | ✓ `group(clicks, by: {user, minute: truncate(ts, "minute")}).{user, minute, n: count(value)}` · view `{final: true}` |
| **Hopping** 2 h every hour | Flink `HOP(TABLE clicks, DESCRIPTOR(ts), INTERVAL '1' HOUR, INTERVAL '2' HOURS)`; Spark `window("ts","2 hours","1 hour")`; Beam `SlidingWindows` | ✓ `group(flatten(clicks.{c: it, w: [truncate(ts, "hour"), add_seconds(truncate(ts, "hour"), -3600)]}.(w.{w: it, user: c.user})), by: {w, user}).{w, user, n: count(value)}`. With `w: windows(ts, 7200, 3600)` it is bearable |
| **Session** 30 min | Flink `SESSION(TABLE clicks PARTITION BY user, DESCRIPTOR(ts), INTERVAL '30' MINUTES)`; Spark `session_window`, append only; RisingWave `OVER (… SESSION WITH GAP …)`, window close only; Beam `Sessions` | `flatten(group(clicks, by: {user}).{user, s: sessions(value, at: ts, gap: 1800)}.(s.{user, start: min(it.ts), n: count(it)}))`: a sketch, the function's shape is to be designed |
| **Top 10 per hour** | Flink: window aggregate, `ROW_NUMBER()` per window, `WHERE rn <= 10`, in that exact shape; Spark: `foreachBatch` and a batch rank; Materialize: `LATERAL … LIMIT` | ✓ `group(clicks, by: {hour: truncate(ts, "hour")}).{hour, top: sort(group(value, by: {url}).{url, n: count(value)}, by: {n: desc(n), url})[:10]}` · one row per hour, nested. The clearest gain over SQL |
| **Duplicates** | Flink `QUALIFY ROW_NUMBER() … = 1` or `DEDUPLICATE(… state_ttl)`; Spark `dropDuplicatesWithinWatermark("id")`; Feldera: two `LATENESS`, a `MIN` and a self-join | nothing: source `{unique: id, lateness: 1h}`; or ✓ `group(clicks, by: {id}).(value[0])`, which keeps every id |
| **Interval join** | Flink `s.order_id = o.id AND s.ts BETWEEN o.ts AND o.ts + INTERVAL '24' HOUR`; Spark: the same with two watermarks; ksqlDB `WITHIN 24 HOURS GRACE PERIOD …` | ✓ `orders.{o: it, id, shipped: shipments[order_id = o.id and ts >= o.ts and ts < add_seconds(o.ts, 86400)]}` · an order with none stays, with `[]`: no outer join |
| **As-of join** | Flink `JOIN rates FOR SYSTEM_TIME AS OF o.ts`, needs a primary key and both watermarks; Feldera, RisingWave `ASOF JOIN` | ✓ `orders.{o: it, id, rate: sort(rates[currency = o.currency and ts <= o.ts], by: {ts: desc(ts)})[0].rate}`. Must be recognised, to keep one old rate per currency as Feldera does [D1]. If `rates` seldom changes, final only with `idle` |
| **Alert on absence** | Flink: outer interval join and `IS NULL`, or a timer in code; Spark: left outer join, waits for *both* sides; Materialize: a filter on `mz_now()` | in event time ✓ `(orders.{o: it, id, shipped: count(shipments[…24 h as above…])})[shipped = 0].{id}` · `{final: true}`, stalls if `shipments` is quiet. By the clock: `group(beats, by: {host}).{host, last: max(value.ts)}`, then keep `(last < add_seconds(now, -300)) ?? false`, with the clock source (`max` is optional, so the test is too) |

A trap met while running these: `orders.{…, shipped: …}[shipped = 0]` is an error, since the filter applies inside each row; it needs `(orders.{…})[…]`. An alert is where every user will meet it.

## 4. What `nq explain` should say
Others each show a part. Flink: the kinds of change per node and numbered advice, in plan vocabulary [F17]. Feldera: which state grows without bound, with a source position, before anything runs [D2]. Materialize: real bytes and rows per node of a running view [M4]. Spark: rows dropped, per batch, as JSON [K5]. None says *when a row is final and what it waits for*. That is the opening.

Five questions, answered in the query's names, for each view:

```
$ nq explain --follow per_minute
gives    one row per user and minute; rows change until final                    → out/per_minute.ndjson, final rows only
final    a row is final when clicks has passed minute + 1 min
         clicks passes a time when a row 30 s later has come on every partition (lateness: 30s)
         a partition without rows holds this back: `idle` is not set
keeps    one number per user and open minute              bounded by time: about 2 minutes of users
drops    rows of clicks more than 30 s behind their partition; counted, `late` is not set
restart  from .nq/state; a changed query would read clicks again from 2 minutes back
```

- **Memory is one of four words**, worst first: *grows with the input* · *grows with the number of `user`* · *bounded by time* · *nothing*, each with the expression of the query that causes it. The first is a warning. With statistics, a number; without, no invented one.
- **Never final** has a reason and what would change it:
  ```
  error: `per_hour` asks for final rows, and `n` can always change
    group(clicks, by: {user, h: hour(ts)})
                                ^^^^^^^^ comes again every day, so this group never closes
    truncate(ts, "hour") does not; or leave out `final: true` and give the view a target with a key
  ```
  (The last line is a hint: AGENTS.md asks for the owner's word before errors carry any.)
- **State that no bound frees**, although rows become final (2.6, 7): `shipments: kept for ever; no order's condition has a lower bound on shipments.ts`.
- **What is recomputed**: nodes that fall back to computing again, with what makes them do it. Snowflake's silent switch is the counter-example.
- **While running, the same page with numbers** (`nq status`, and on stderr when something stalls): each source's watermark and lag, *which partition* holds it, late and set-aside rows, rows and bytes per node, the oldest open group.
- **Test**: run the corpus with random watermarks; no row reported final may change, and no node reported bounded may grow.

## 5. Decisions this raises for the owner
Language semantics: lateness at the source, with two names for two tolerances (2.1); a single run drops late rows too (2.2); the clock as a source instead of `now()` (2.5). Configuration: `idle`, `max_ahead`, `unique`, `changes: false`, `every`. Functions: `truncate` by a multiple (needed now), `windows`, `sessions`.

## 6. Not checked
Reachable from here: GitHub and search excerpts only, not the vendors' sites. So Snowflake, Databricks and Confluent rest on excerpts; the Dataflow paper, Bytewax, DuckDB and part of `kcat` and `jq` on memory. Nothing was run in another system: "drops per window" is from documentation and code. "Internal consistency in streaming systems" (Brandon, 2021), on systems whose outputs match no input, was not readable and is worth reading for the oracle test.

## Sources
- Flink, `https://github.com/apache/flink/blob/master/docs/content/docs/` +: **F3** `sql/reference/queries/changelog.md` · **F4** `sql/reference/queries/window-tvf.md` · **F6** `sql/reference/queries/deduplication.md`, `window-topn.md` · **F7** `dev/datastream/event-time/generating_watermarks.md` · **F8** `concepts/sql-table-concepts/time_attributes.md` · **F10** `sql/reference/queries/joins.md` · **F11** `dev/table/functions/ptfs.md` · **F12** `concepts/sql-table-concepts/overview.md` · **F13** `concepts/sql-table-concepts/determinism.md` · **F14** `ops/state/disaggregated_state.md` · **F15** `sql/materialized-table/overview.md`, `statements.md` · **F16** `dev/datastream/operators/windows.md` · **F17** `sql/reference/utility/explain.md`
- Flink code, `https://github.com/apache/flink/blob/master/flink-table/` +: **F1** `flink-table-planner/src/main/scala/org/apache/flink/table/planner/plan/optimize/program/FlinkChangelogModeInferenceProgram.scala` · **F5** `flink-table-runtime/src/main/java/org/apache/flink/table/runtime/operators/window/tvf/common/WindowAggOperator.java` · **F9** `flink-table-runtime/src/main/java/org/apache/flink/table/runtime/operators/wmassigners/WatermarkAssignerOperator.java`
- **F2** https://github.com/apache/flink-connector-kafka/blob/main/docs/content/docs/connectors/table/upsert-kafka.md
- Beam, `https://github.com/apache/beam/blob/master/` +: **B1** `website/www/site/content/en/documentation/programming-guide.md` · **B2** `runners/core-java/src/main/java/org/apache/beam/runners/core/LateDataDroppingDoFnRunner.java` · **B3** `website/www/site/content/en/documentation/sdks/yaml.md`
- Spark, `https://github.com/apache/spark/blob/` +: **K1** `master/docs/streaming/apis-on-dataframes-and-datasets.md` · **K2** `master/sql/core/src/main/scala/org/apache/spark/sql/execution/streaming/operators/stateful/statefulOperators.scala` · **K3** `master/docs/streaming/structured-streaming-transform-with-state.md` · **K4** `master/docs/streaming/real-time-mode.md` · **K5** `master/sql/api/src/main/scala/org/apache/spark/sql/streaming/progress.scala`
- RisingWave: **R1** https://docs.risingwave.com/processing/emit-on-window-close · **R2** https://docs.risingwave.com/processing/sql/time-windows · **R5** https://docs.risingwave.com/processing/sql/temporal-filters (read in `risingwavelabs/risingwave-docs`) · **R3** https://github.com/risingwavelabs/risingwave/blob/main/src/stream/src/executor/watermark_filter.rs · **R4** https://github.com/risingwavelabs/risingwave/blob/main/src/frontend/src/optimizer/plan_node/stream_sink.rs
- Materialize, `https://github.com/MaterializeInc/materialize/blob/main/doc/user/content/` +: **M1** `serve-results/isolation-level.md` · **M2** `transform-data/patterns/temporal-filters.md` · **M3** `sql/subscribe.md` · **M4** `sql/explain-analyze.md`
- Feldera, `https://github.com/feldera/feldera/blob/main/docs.feldera.com/docs/` +: **D1** `tutorials/time-series.md` · **D2** `sql/streaming.md` · **D3** `sql/system.md` · **D4** `sql/datetime.md` · **D5** `connectors/sources/kafka.md`
- Arroyo, `https://github.com/ArroyoSystems/arroyo-docs/blob/main/src/content/docs/` +: **A1** `sql/updating-tables.mdx` · **A2** `sql/ddl.mdx` · **A3** `concepts.mdx` · **A5** `sql/windows.mdx`; **A4** https://github.com/ArroyoSystems/arroyo/tree/master/crates/arroyo-worker/src/arrow (`tumbling_aggregating_window.rs`, `session_aggregating_window.rs`)
- ksqlDB, `https://github.com/confluentinc/ksql/blob/master/docs/` +: **Q1** `concepts/time-and-windows-in-ksqldb-queries.md` · **Q2** `developer-guide/ksqldb-reference/select-push-query.md`. Pathway: **P1** https://github.com/pathwaycom/pathway/blob/main/docs/2.developers/4.user-guide/40.temporal-data/20.behaviors.md
- dbt, `https://github.com/dbt-labs/docs.getdbt.com/blob/current/` +: **T1** `website/docs/build/incremental-microbatch.md` · **T2** `website/docs/build/incremental-models.md` · **T3** `website/docs/reference/resource-configs/snowflake-dynamic-tables.md`
- Command line: **J1** https://github.com/jqlang/jq/blob/master/docs/content/manual/v1.8/manual.yml · **J2** https://github.com/edenhill/kcat/blob/master/README.md · **J3** https://github.com/redpanda-data/benthos/blob/main/internal/impl/pure/buffer_system_window.go
