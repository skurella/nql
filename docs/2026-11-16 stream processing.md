# Stream processing and NQL

Status: **exploratory.** This is a learning text and a design
discussion, not a spec. Nothing in it is agreed. Every NQL function it
uses that does not exist in `docs/query-language.md` or
`docs/2026-11-10 language evolution.md` is marked *hypothetical* where
it first appears, and the decisions it raises are collected in
[Chapter 19](#19-open-decisions).

## How to read this

The document has four parts.

- **Part I — Stream processing from scratch** (Chapters 1–9) teaches
  the concepts that Flink, Spark Structured Streaming and similar
  systems are built on: event time, windows, watermarks, triggers and
  output modes, state, streaming joins, checkpoints, and the duality
  of streams and tables. It assumes you know query languages and
  planners well, and streaming not at all. It mentions NQL only in
  short "NQL note" asides.
- **Part II — NQL over streams** (Chapters 10–14) proposes how NQL's
  existing model (cardinality, alignments, lifts, the single-tier LQP)
  extends to unbounded inputs. It introduces the terms *final*,
  *closed* (for a list) and *closing condition*.
- **Part III — Workloads** (Chapter 15) takes seven business
  problems. For each it gives the problem, a solution in Flink (the
  DataStream API, Flink SQL, or both), a solution in Spark Structured
  Streaming, a proposed NQL query, and a comparison.
- **Part IV — Incremental view maintenance and open questions**
  (Chapters 16–19) explains how IVM works in general, how it could be
  implemented for NQL's nested model, where it differs from stream
  processing, and what needs deciding.

A glossary of streaming terms is at the end.

Code in Flink and Spark is written against recent versions (Flink
1.19+/2.x, Spark 3.5/4.x). It is illustrative: imports, serializers and
connector configuration are left out unless they matter to the point.

---

# Part I — Stream processing from scratch

## 1. Bounded and unbounded data

### 1.1 The batch picture you already have

A batch query runs over a *bounded* input: a table whose contents are
fixed while the query runs. The query reads everything, computes, and
returns one result. If the input changes later, you run the query again.
Everything in NQL today works this way: the executor walks the LQP over
a complete catalog and produces one Python value.

Two properties of batch make life easy:

1. **Completeness.** When an aggregate like `count(orders)` runs, all
   orders are there. The answer is the answer.
2. **Freedom of order.** The executor may read rows in any order,
   evaluate subexpressions in any order, and materialize anything it
   likes, because nothing happens "during" the query from the outside
   world's point of view.

### 1.2 The streaming picture

A *stream* is an input that never ends: clicks on a website, payments,
sensor readings, database change events. New rows keep arriving, and
the business wants answers *while* they arrive, not at some end that
never comes:

- "How many clicks did each user make in each 5-minute period?" —
  wanted a few seconds after each period ends, not tomorrow.
- "Alert me when an order has not shipped within 24 hours" — wanted
  at hour 24, not when someone runs a report.
- "Keep the search index's copy of each customer up to date" — wanted
  within seconds of every database change.

A *stream processor* is a long-running program that consumes unbounded
inputs and produces outputs continuously. Flink and Spark Structured
Streaming are the two most common open-source ones; Kafka Streams,
Google Dataflow (Apache Beam), RisingWave, Materialize, Feldera and
Arroyo are others.

Both batch properties above break:

1. **No completeness.** `count(clicks)` over a stream has no final
   answer. Any answer is "the answer so far". To get a final answer
   you must ask about a *bounded piece* of the stream — such as "the
   clicks between 10:00 and 10:05" — and even then you must know when
   that piece is complete. Chapters 3 and 4 are about exactly this.
2. **No freedom of order.** The processor sees rows in arrival order,
   one at a time or in small batches, and cannot keep everything
   forever. What it remembers between rows is its *state*
   (Chapter 6), and the size of that state is the central cost of a
   streaming job.

#### The dataflow model

A streaming job is a *graph of operators*. The leaves are *sources*
that read input, such as a Kafka topic; the inner nodes are
*transformations* such as filter, map, aggregate and join; the roots
are *sinks* that write results somewhere. Rows flow along the edges.
For an operator, *upstream* means the operators that feed it and
*downstream* means the operators it feeds.

Each operator runs as several parallel instances, called *tasks*, each
handling a share of the rows. An operator that needs all rows with the
same key together, such as `keyBy` in Flink's DataStream API or
`GROUP BY` in SQL, is fed by a *shuffle*: the upstream tasks route
each row to a downstream task chosen by hashing its key, so that all
rows with the same key reach the same task. That task, and only that
task, then holds the state for the key (Chapter 6).

#### Kafka in one paragraph

Most examples in this text read from Kafka, and several chapters rely
on how it stores data. A Kafka *topic* is split into *partitions*.
Each partition is an append-only log: rows are only ever added at the
end, and each is numbered by its *offset*, its position in the
partition. A consumer records the offset it has read up to (its
*position*), and can re-read from any earlier offset. The topic keeps
rows for a configured *retention* time. With *log compaction*, it
instead keeps only the latest row per key, which makes the topic a
changelog of a table (Chapter 5.3).

### 1.3 The two families of answers

There are two ways to answer a question over an unbounded input, and
the whole field is organized around the tension between them.

- **Continuously updated answers.** Keep a result that is correct for
  everything seen so far, and update it whenever input arrives.
  "Total revenue so far" goes 100, 150, 230, … Downstream consumers
  must be able to accept *updates*: the result row for "total revenue"
  changes. This is *incremental view maintenance* (IVM): the result is
  a view over the inputs, maintained as the inputs change.
- **Final answers about bounded pieces.** Wait until a bounded piece
  of the stream is complete, compute its answer once, and emit it
  once. "Revenue between 10:00 and 10:05 was 4,210" is emitted at
  about 10:05 and never changes. Consumers only ever see new rows,
  never changes to old ones (*append-only* output).

Real systems do both, and most of the machinery in this document —
watermarks, triggers, retractions — exists to decide, for each piece
of a result, whether it is still changing or final.

> **NQL note.** Part II proposes that an NQL query over streams has
> one meaning — the value the query would have over the tables the
> streams fill — and that "final" is a property the planner can prove
> about parts of that value. Both families of answers then come from
> the same query.

## 2. Time

### 2.1 Event time and processing time

Every row in a stream has (at least) two times:

- **Event time** — when the thing happened in the world: when the
  user clicked, when the payment was authorized. It is a field of the
  row, set by whoever produced the event.
- **Processing time** — when the stream processor sees the row: the
  wall clock of the machine running the operator.

Between them sits *skew*: network delays, a phone that was offline in
a tunnel for twenty minutes and then uploads its buffered clicks, a
Kafka partition that a consumer fell behind on, a job that was down
for an hour and is now catching up.

<!-- book: figure="figures/time-skew.tikz" caption="Event time and processing time: rows arrive out of order, and one arrives very late" label="fig:time-skew" -->
```
event time      10:00  10:01  10:02  10:03  10:04
                  │      │      │      │      │
                  ▼      ▼      ▼      ▼      ▼
processing     10:00:01  10:01:02  10:03:30  10:03:10  10:21:00
time              a        b          c         d          e
                                   (late)            (phone in a tunnel)
```

Here `c` (event time 10:02) arrives after `d` (event time 10:03): the
stream is *out of order* with respect to event time. `e` is very late.

There is a third time, **ingestion time**: when the event entered the
messaging system (such as a Kafka broker's append timestamp). It
behaves like processing time, but it is assigned once and stored with
the row, so reprocessing sees the same values. It is nearly monotonic
per partition: it comes from the broker's wall clock, which can step
back, for example after a leader change.

### 2.2 Why event time is usually right

A question like "clicks per user between 10:00 and 10:05" is almost
always meant in event time. If you answer it in processing time, the
answer depends on network weather and on whether the job was
restarted: reprocessing yesterday's data at high speed would put a
whole day's clicks into a few processing-time minutes. Answers in
event time are *deterministic*: the same input gives the same answer
however fast or slowly it is processed.

Processing time is still used when:

- latency matters more than correctness ("approximately what is
  happening now"), or
- the question genuinely is about the processor ("how many messages
  did we handle per second"), or
- the data has no trustworthy event time.

> **NQL note.** Determinism is what lets a streaming result be compared
> with a batch result. Part II depends on event time; processing time
> is treated as a source of non-determinism to be kept at the edges
> (Chapter 18).

## 3. Windows

### 3.1 Why windows

An aggregate over an unbounded stream never finishes. A *window*
splits the stream into bounded pieces by event time, so each piece can
be aggregated and finished. A window is usually identified by its
interval `[start, end)`.

Windows are almost always combined with a *key*: "clicks per *user*
per 5 minutes" has one window per user per period. Streaming systems
call this a *keyed window*. The key lets the work be partitioned
across machines: all rows with the same key go to the same parallel
instance of the operator.

### 3.2 Tumbling windows

*Tumbling* windows are fixed-size, non-overlapping, and cover the time
line with no gaps. With size 5 minutes: `[10:00, 10:05)`,
`[10:05, 10:10)`, … Every row falls into exactly one window, computed
from its event time alone:

<!-- book: caption="Start and end of the tumbling window containing a timestamp" label="lst:tumbling-formula" -->
```
start = ts - (ts mod size)          (with an optional offset)
end   = start + size
```

<!-- book: figure="figures/tumbling.tikz" caption="Tumbling windows of 5 minutes: every row falls into exactly one window" label="fig:tumbling" -->
```
time   10:00        10:05        10:10        10:15
       |─── w1 ─────|─── w2 ─────|─── w3 ─────|
rows     a  b   c      d            e   f
```

Use: periodic reporting ("per minute", "per hour", "per day").

### 3.3 Hopping (sliding) windows

*Hopping* windows have a size and a *slide* (also called *hop*)
smaller than the size, so they overlap. Size 10 minutes, slide 5
minutes: `[10:00, 10:10)`, `[10:05, 10:15)`, `[10:10, 10:20)`, …
Each row belongs to `size / slide` windows.

<!-- book: figure="figures/hopping.tikz" caption="Hopping windows of size 10 minutes and slide 5 minutes: each row falls into two windows" label="fig:hopping" -->
```
time   10:00   10:05   10:10   10:15   10:20
       |──── h1 ──────|
               |──── h2 ──────|
                       |──── h3 ──────|
rows       a       b       c
```

Here `b` (10:07) is in `h1` and `h2`. Use: smoothed metrics ("error
rate over the last 10 minutes, updated every 5").

Flink calls these *sliding* windows in the DataStream API and `HOP` in
SQL; Spark calls them sliding windows via `window(ts, size, slide)`.

A related kind is the *cumulating* window (Flink SQL `CUMULATE`): a
window that grows in steps within a fixed period, such as "revenue
from midnight to now, updated every 5 minutes". Each step is a window
`[midnight, midnight + k·step)`.

### 3.4 Session windows

*Session* windows have no fixed size. A session is a burst of activity
for one key, ended by a *gap* of inactivity. With a 30-minute gap,
clicks at 10:00, 10:10, 10:25 form one session; a click at 11:30
starts a new one.

<!-- book: figure="figures/sessions.tikz" caption="Session windows with a 30-minute gap: a session ends one gap after its last click" label="fig:sessions" -->
```
time   10:00 10:10 10:25          11:30 11:35
user1    x     x     x              x     x
         |── session 1 ──|          |─ s2 ─|
                (ends 10:55 =  last + gap)
```

Session windows are *data-dependent*: you cannot compute a row's
window from the row alone; it depends on the neighbours. That makes
them the hardest of the common windows:

- **Merging.** Processors implement sessions by giving each row a
  provisional window `[ts, ts + gap)` and merging windows that
  overlap. A late row can *bridge* two sessions: rows at 10:00 and
  10:40 are two sessions with a 30-minute gap, until a row at 10:20
  arrives and merges them into one. Anything already emitted for the
  two separate sessions is now wrong.
- **Unbounded length.** A user (or a bot) that clicks every 29
  minutes forever has one session forever.

Use: user behaviour analytics (session length, pages per session,
conversion per session), device activity periods, trip detection from
GPS points.

### 3.5 Global windows and count windows

A *global* window puts all rows of a key in one window that never
ends; it only produces output if you add a custom *trigger*
(Chapter 5). *Count* windows ("every 100 rows") are built on global
windows. They are not about time, so the rest of this document
ignores them.

### 3.6 Window assignment and per-window computation

It helps to separate two things:

- **Window assignment**: which window(s) a row belongs to. For
  tumbling and hopping windows, a pure function of the row's event
  time. For sessions, a function of the key's other rows.
- **Per-window computation**: what is computed per window: a count, a sum,
  the top 10 items, the full list of rows.

(Flink calls this the window function. This document avoids that
name, because SQL's `OVER (…)` window functions are something else,
and the evolution doc's deferred "window functions" are a third
thing; Chapter 15 calls `tumble` and `hop` window-assignment
functions.)

If the per-window computation is an *incremental aggregate* (count, sum, min,
max, average as sum and count), the processor never stores the rows;
it keeps one *accumulator* per window and updates it as each row
arrives. If the computation needs all rows (median, top-N with ties, "the
list of pages visited in order"), the processor must buffer every row
of the window until it fires (computes and emits its result;
Chapter 5). That difference is often a factor of
1000 in state size.

> **NQL note.** In NQL, a window is a `group` key, and the window's rows
> are the group's `value` list. Whether `value` is ever stored follows
> from what the query reads from it (Chapter 12).

## 4. Watermarks

### 4.1 The question watermarks answer

A tumbling window `[10:00, 10:05)` is complete when every row with
event time before 10:05 has arrived. In an out-of-order stream, the
processor can never be *sure* of that: a phone could come out of a
tunnel at any moment with a click from 10:03.

A **watermark** is the processor's declaration:

> *Watermark(t)*: "I do not expect any more rows with event time
> earlier than `t`."

A watermark is a timestamp that flows through the job alongside the
data and only moves forward. When the watermark passes the end of a
window, the window is considered complete, and its result can be
computed and emitted.

The watermarks in the next figure are illustrative: they are placed
by hand to show the idea, not computed by any particular strategy.
How real sources compute watermarks is the subject of 4.2.

<!-- book: figure="figures/watermark-arrival.tikz" caption="Rows in arrival order with watermarks: a window is complete when the watermark passes its end" label="fig:watermark-arrival" -->
```
arrival order →
rows:        a(10:01) b(10:03) c(10:02) W(10:00) d(10:06) e(10:04) W(10:05) f(10:07)
                                         │                          │
                                  nothing complete yet       [10:00,10:05) complete:
                                                              a, b, c, e counted
```

### 4.2 Where watermarks come from

Watermarks are generated at the sources, usually by a *watermark
strategy*:

- **Bounded out-of-orderness** (the common one): watermark = largest
  event time seen so far, minus a fixed allowance. With an allowance
  of 5 seconds: having seen 10:00:30, the watermark is 10:00:25. This
  says "rows are at most 5 seconds out of order". It is a *heuristic*:
  if a row is more than 5 seconds out of order, the watermark was
  wrong, and that row is *late*.
- **Monotonic timestamps**: the source guarantees order (for example,
  a database log); the watermark equals the latest event time.
- **Perfect watermarks**: when the source knows completeness
  exactly — for instance, a file source that knows it has read every
  file for an hour, or a log with a sequence number per event-time
  partition. Rare in practice.
- **Punctuated watermarks**: the data itself carries markers ("end of
  batch 17").

A watermark strategy is a trade-off between **latency** and
**completeness**. A large allowance waits longer before firing
windows (results are later) but fewer rows are late (results are more
correct). A small allowance gives faster, less complete results.

### 4.3 Watermarks across parallel inputs

A job reads from many partitions in parallel, and an operator can have
several inputs (a join has two; a parallel operator receives from many
upstream instances). Each input has its own watermark. An operator's
watermark is the **minimum** over its inputs: it can only claim "no
more rows before `t`" if every input claims it.

<!-- book: figure="figures/watermark-min.tikz" caption="An operator's watermark is the minimum of its inputs' watermarks" label="fig:watermark-min" insert -->

That rule has two famous consequences:

- **One slow partition holds back everything.** If one Kafka partition
  stops receiving data, its watermark stops advancing, and so does
  every downstream operator's. No windows fire. Flink handles this
  with *idleness*: a source partition that has not produced data for a
  configured time is marked idle and excluded from the minimum.
- **Watermark alignment.** (Flink's term; unrelated to NQL's
  *alignment*.) If one source is far ahead of another, a
  join must buffer the fast side until the slow side catches up.
  Flink can pause fast sources (*watermark alignment*) to bound that
  buffer.

Spark Structured Streaming computes one *global* watermark per query
at the end of each micro-batch, by default the minimum over all
inputs' watermarks (configurable to the maximum, which trades
correctness for latency).

### 4.4 Late data

A row whose event time is before the current watermark is **late**.
Its window may already have fired (computed and emitted its
result; Chapter 5.1). Options:

1. **Drop it.** The default in many configurations. Simple, and the
   emitted results stay final, but silently incomplete. Count dropped
   rows so you know.
2. **Allowed lateness.** Keep a window's state for an extra period
   after it fires (Flink `allowedLateness`). A late row within that
   period updates the window, and the processor emits an *updated*
   result. Downstream must accept updates.
3. **Side output.** Route late rows to a separate stream (Flink
   `sideOutputLateData`) for separate handling: a correction job, a
   dead-letter table, a metric.

Spark's watermark is computed like bounded out-of-orderness: the
maximum event time seen, minus the delay given in
`withWatermark("ts", "10 minutes")`. It plays a double role: rows
older than the watermark may be dropped, and state for windows older
than the watermark is evicted. In append mode it delays output exactly
as a Flink watermark does. In update mode, where a window's changing
result is emitted as it goes, the delay behaves more like Flink's
allowed lateness: how long a window keeps accepting rows.

### 4.5 Watermarks are about state as much as output

Watermarks also tell the processor what it can **forget**. Once the
window `[10:00, 10:05)` has fired and its allowed lateness has passed,
its accumulator can be deleted. Without watermarks, a windowed
aggregation would keep every window ever opened. Many streaming
operators — interval joins, deduplication, session windows — use the
watermark only for this: to bound state.

> **NQL note.** Part II turns "the watermark passed the end of this
> window" into a general rule: every list the query produces may carry
> a *closing condition*, an expression that says when the watermark
> has made that list complete (Chapter 11).

## 5. Triggers, output modes and changelogs

### 5.1 Triggers

A **trigger** decides when a window's result is computed and sent
downstream. The default event-time trigger fires once, when the
watermark passes the window's end. Others:

- **Early firings**: emit a provisional result every minute of
  processing time while the window is open ("revenue so far this
  hour"), then a final one at the watermark.
- **Late firings**: emit an updated result for each late row within
  the allowed lateness.
- **Count triggers**: fire every N rows.

Early and late firings mean one window produces several results over
time. That raises the question of what downstream does with them.

### 5.2 Output modes

Spark names three output modes, which are a good general vocabulary:

- **Append**: only rows that will never change are emitted. Each
  result row is emitted exactly once. Requires the processor to know
  when a row is final — for aggregates, a watermark and event-time
  windows.
- **Update**: rows that changed since the last trigger are emitted. A
  consumer must know which earlier row each update replaces, which
  needs a *key* (the group key, the window). Typical sinks: key-value
  stores, upsert topics, databases with `MERGE`.
- **Complete**: the entire result is emitted at every trigger. Only
  practical for small results such as dashboards.

### 5.3 Changelogs and retractions

Flink represents a changing result as a **changelog stream**: a stream
of rows each tagged with a change kind.

<!-- book: caption="Changelog row kinds in Flink" label="tbl:changelog-kinds" widths="0.15 0.85" -->
| Kind | Meaning |
| --- | --- |
| `+I` | insert a new row |
| `-U` | retract the old version of a row that is about to be updated |
| `+U` | insert the new version of that row |
| `-D` | delete a row |

A stream with only `+I` is *append-only* (insert-only). A stream with
`-U`/`+U`/`-D` is an *updating* or *retracting* stream. An *upsert*
stream drops the `-U` and identifies rows by a key instead: `+U` with
key `k` means "replace the row with key `k`".

Retractions propagate. If a window count changes from 3 to 4, the
operator sends `-U(3)` and `+U(4)`. A downstream "sum of counts" must
subtract 3 and add 4. A downstream "max of counts" must remove 3 from
its multiset and add 4. Every operator in a job must be able to
consume and produce the kinds of changes flowing into it. Some can
do so only at a high cost: a `ROW_NUMBER()`-based top-N fed by an
updating input must keep every row so it can recompute ranks when a
row is retracted.

The planner of Flink SQL infers, for every operator, whether its
output is insert-only, updating with retractions, or upsert, and
rejects plans whose sink cannot accept what reaches it. ("Table sink
doesn't support consuming update changes" is a common Flink SQL
error.) An upsert source (such as a compacted Kafka topic read with
Flink's `upsert-kafka` connector) carries no `-U` rows; Flink inserts
a stateful operator, `ChangelogNormalize`, which keeps the latest row
per key to produce the missing retractions.

Two further facts about changelogs matter later:

- **Monotonic queries need no retractions.** If a query's result can
  only grow as input grows (filters, projections and inner joins over
  append-only inputs), it can emit rows immediately and never retract
  them, without waiting for a watermark. Not every join qualifies: an
  outer join emits a null-padded row for a row that has no match yet,
  and must retract that row when a match arrives.
- **Changelogs can show states that never existed.** Flink SQL
  processes changes one at a time, so a downstream consumer can briefly
  see a result that corresponds to no consistent input: a join's
  output retracted before its replacement arrives, or one side of a
  database transaction applied without the other. IVM systems that tag
  changes with logical times (Chapter 16.7) avoid this. For CDC input,
  grouping changes by source transaction needs the transaction
  metadata that tools like Debezium can publish alongside the changes.

> **NQL note.** A changelog is the stream form of IVM. Chapter 13
> discusses what a changelog of a *nested* value looks like: an update
> deep inside a nested list must say which row of which list changed.

## 6. State

### 6.1 What state is

**State** is whatever an operator remembers between rows. Examples:

<!-- book: caption="State kept by common operators" label="tbl:operator-state" widths="0.3 0.7" -->
| Operator | State |
| --- | --- |
| filter, projection | none |
| windowed count | one counter per open window per key |
| windowed top-N | per open window: every candidate, or a bounded heap if the input is append-only |
| deduplication | the set of keys seen recently |
| two-stream join | each side's rows that could still match a future row of the other side |
| session window | per key: the rows (or accumulator) of the open session |

**Keyed state** is partitioned by the key of the input, so each
parallel instance holds the state for its keys only. This is how
streaming jobs scale: state is spread across machines by key, and
rescaling moves key ranges between instances.

### 6.2 State backends

State must survive failures (Chapter 8) and can be far larger than
memory. Flink offers a heap backend (objects in JVM memory) and a
RocksDB backend (an embedded on-disk key-value store per instance,
which can hold terabytes and supports *incremental* checkpoints that
upload only changed files). Flink 2.0 adds ForSt, a *disaggregated*
state backend that keeps state in remote storage (such as S3) rather
than on the local disk. Spark's state store has an HDFS-backed
in-memory provider and a RocksDB provider.

### 6.3 Bounded and unbounded state

The single most important property of a streaming job is whether its
state is **bounded**: whether it stops growing once the job reaches a
steady state.

- A tumbling-window count is bounded: windows are evicted after the
  watermark passes them.
- A regular join of two streams (`orders JOIN shipments ON id`)
  without a time condition is unbounded: any order might match a
  shipment arriving a year from now, so every order must be kept
  forever.
- A non-windowed `GROUP BY user` aggregation is bounded by the number
  of users. Fine for a few million users, not for one key per request.

The tools for bounding state are:

1. **Watermark-based eviction**: anything the watermark proves can no
   longer change can be emitted and forgotten.
2. **Time conditions in joins**: an interval join says "a shipment
   matches an order only within 24 hours", which lets both sides
   expire.
3. **State time to live (TTL)**: a blunt instrument. Forget state that has not been
   touched for some time, accepting that results involving it become
   wrong. Flink SQL's `table.exec.state.ttl` applies it to all
   operators of a job.

A recurring theme of this document: in a language whose query has a
precise meaning, *unbounded state can be detected at compile time*,
and the user can be told which part of the query causes it.

### 6.4 Timers

Low-level APIs (Flink's `KeyedProcessFunction`, Spark 4's
`transformWithState`) let user code keep its own keyed state and
register **timers**: callbacks that fire for a
key at a given time. An *event-time timer* fires when the watermark
passes its time; a *processing-time timer* when the wall clock does.
Windows are built on event-time timers: a window registers a timer at
its end, and the timer fires the window. Hand-written jobs use timers
for anything time-based that the built-in operators do not cover:
"if nothing happened for this key by time T, do something". Timers
are part of the state and are checkpointed with it. Spark's older
`applyInPandasWithState` and `flatMapGroupsWithState` have no general
timers, only one timeout per group. Several of the Flink and Spark
solutions in Part III are written with timers.

## 7. Joins on streams

Joins are where streaming departs furthest from batch. A batch join
sees both inputs whole. A streaming join sees two growing inputs and
must decide, for each arriving row, what it can emit now and what it
must remember.

### 7.1 Regular (unbounded) join

`orders JOIN customers ON orders.customer_id = customers.id`, where
both sides are streams (or changelogs of tables). The operator stores
every row of both sides, indexed by the join key. An arriving order
probes the stored customers and emits matches; an arriving customer
probes the stored orders. If the customer row is later updated, the
operator retracts every joined row for the old version and emits new
ones.

Correct and general, but the state is both inputs, forever. For
changelogs of database tables (whose size is bounded by the table)
this is often acceptable; for event streams it is not.

### 7.2 Interval join

A join with a time bound between the two sides:
`shipments.ts BETWEEN orders.ts AND orders.ts + INTERVAL '24' HOUR`.
Once the watermark passes `order.ts + 24h`, no shipment can match that
order any more; the order is evicted. Likewise a shipment can only
match orders from the 24 hours before it.

<!-- book: figure="figures/interval-join.tikz" caption="An interval join: an order matches the shipments of the next 24 hours and is evicted afterwards" label="fig:interval-join" insert -->

An **outer** interval join can also emit "orders with no shipment":
when the watermark passes `order.ts + 24h` and nothing matched, it
emits the order padded with nulls. This is how "this did not happen in
time" questions are answered without hand-written timers.

### 7.3 Window join

Join the rows of both streams that fall into the same window: "page
views and ad clicks in the same 5-minute tumbling window, per user".
State is per window and evicted when the window is complete.

### 7.4 Temporal (versioned) join

Enrich each event with the value of a slowly changing table **as of
the event's time**: each payment gets the exchange rate that was valid
when the payment happened, not the rate now. The table must be
*versioned*: its history is kept, each version valid from some time.
The operator keeps, per key, the versions that a future event could
still need, and uses the watermark to drop versions that are older
than the newest version before the watermark.

The alternative is a **lookup join**: for each event, query an
external database for the *current* value at processing time. Cheap
to state, but not deterministic: reprocessing gives different
answers.

### 7.5 The shape of streaming joins

Every streaming join answers two questions:

1. **Which stored rows of one side can still match future rows of the
   other side?** That decides state.
2. **When is the set of matches for a row complete?** That decides
   whether outer-join padding and final results can be emitted.

Both are answered by time conditions plus watermarks.

> **NQL note.** NQL has no join operator. A correlated filter inside a
> projection — `orders.{o: it, shipped: shipments[order_id = o.id]}` —
> is how NQL joins, and its result is nested: each order with its list
> of matching shipments. Question 2 above becomes "when is this
> order's `shipped` list complete?", which is exactly what a closing
> condition answers (Chapter 11).

## 8. Fault tolerance: checkpoints and exactly-once

### 8.1 The problem

A streaming job runs for months on many machines. Machines fail. When
an instance dies, its state (counters, buffered rows, join indexes) is
lost. Restarting from scratch would mean re-reading months of input.
Restarting from "now" would lose the state and produce wrong results.

The solution is to periodically take a **checkpoint**: a consistent
snapshot of all operator state, together with the input position
(such as Kafka offsets) that the state corresponds to. On failure, the
job restores the latest checkpoint and re-reads the input from the
recorded positions.

### 8.2 Consistency: why it is hard

"Consistent" means: the snapshot equals the state the job would have
had if it had processed exactly the input up to the recorded positions
and nothing more. In a distributed job, operators run concurrently,
and rows are in flight between them. Simply asking each operator to
save its state "now" gives a snapshot in which some rows were counted
upstream but not yet downstream, or downstream but whose input
position was not recorded.

### 8.3 Flink: barriers (Chandy–Lamport)

Flink's checkpoints are a variant of the Chandy–Lamport distributed
snapshot algorithm, called *asynchronous barrier snapshotting*. It
needs **replayable sources**: inputs that can be re-read from a
recorded position, such as a Kafka topic (Chapter 1.2 describes
topics, partitions and offsets).

1. The coordinator tells every source to start checkpoint `n`. Each
   source records its read position and injects a **barrier** `n`
   into its output stream. The barrier is a marker row that splits
   the stream into "before checkpoint `n`" and "after".
2. When an operator has received barrier `n` on **all** its inputs, it
   snapshots its state and forwards the barrier. Rows that arrive on
   an input after its barrier, while other inputs' barriers are still
   pending, are held back (**barrier alignment**, again unrelated to
   NQL's alignments), so the snapshot contains exactly the effects of
   pre-barrier rows. Because of this, the snapshot needs no record of
   rows in flight between operators, which the original Chandy–Lamport
   algorithm stores.
3. When every task has acknowledged barrier `n`, the checkpoint is
   complete.

<!-- book: figure="figures/barriers.tikz" caption="Checkpoint barriers in a job: an operator snapshots its state once barrier n has arrived on all of its inputs" label="fig:barriers" insert -->

Barrier alignment can stall a job under **backpressure**: when a
downstream operator is slower than its input, buffers between
operators fill up and upstream operators are made to wait, so a
barrier can take a long time to travel through the full buffers.
*Unaligned checkpoints* avoid waiting: the barrier overtakes the rows
queued ahead of it, the operator snapshots immediately, and the rows
the barrier overtook are stored as part of the checkpoint. This is
closer to the original Chandy–Lamport algorithm, at the cost of larger
checkpoints.

State is written asynchronously to durable storage (S3, HDFS). With
RocksDB, checkpoints are incremental: only the new files of RocksDB's
on-disk storage (its immutable *SST* files) are uploaded. Flink also
has *changelog* state backends that continuously
upload a log of state changes so checkpoints complete quickly.

### 8.4 Spark: micro-batches and a write-ahead log

Spark Structured Streaming runs a streaming query as a sequence of
**micro-batches**. Before batch `n` runs, the driver writes to an
*offset log* the exact input range batch `n` will read. Each stateful
operator writes a new *version* of its state store for batch `n`.
After the batch's output is written, the driver records batch `n` in
a *commit log*. On restart, Spark finds the last committed batch,
loads state version `n`, and re-runs any batch whose offsets were
logged but not committed, reading exactly the same input. Because
micro-batches are deterministic, the re-run computes the same
output. All of this lives under the query's `checkpointLocation`.

### 8.5 Exactly-once, end to end

Restoring state gives **exactly-once state**: every input row affects
the state exactly once, even across failures. Output is harder:
between the last checkpoint and a failure, the job may have written
output that it will write *again* after the restore. Three ways to get
exactly-once *output*:

- **Idempotent sinks**: writing the same row twice has the same effect
  as once — upserts by key into a database, writes keyed by
  `(batch id, partition)`.
- **Transactional sinks (two-phase commit)**: output written between
  checkpoints goes into an open transaction, committed only when the
  checkpoint completes. Flink's Kafka sink does this with Kafka
  transactions; consumers read with `isolation.level=read_committed`.
  Output becomes visible only at checkpoint intervals, which adds
  latency.
- **Deterministic replay plus deduplication by batch id** (Spark's
  `foreachBatch` with the `batchId` argument).

Without these, you get **at-least-once** output: duplicates after
failures.

### 8.6 Savepoints and evolving a job

A **savepoint** is a checkpoint taken on purpose, in a portable format,
to stop a job and start a *changed* version of it from the same state:
deploy a bug fix without losing a month of session state. For this to
work, the new job must find each operator's old state. Flink matches
operators by a user-assigned `uid`; if the job graph changes and
operators have no stable `uid`s, the state cannot be matched. State
*schemas* can evolve within limits (adding a field to a POJO or Avro
type), but changing what a state means (a count becomes a sum) needs
a hand-written migration, typically with Flink's State Processor API.

Flink SQL makes this harder: the planner generates the operators and
their ids, so a small change to a query can produce a different graph
whose state is incompatible. In practice many SQL query changes mean
restarting from scratch and re-reading input. Spark has a similar
rule: certain changes to a query (to its stateful operators, grouping
keys, or join conditions) are not allowed when restarting from an
existing checkpoint.

> **NQL note.** NQL could make state identity derivable from the
> query's names rather than generated operator ids (Chapter 14).

## 9. Streams and tables

### 9.1 The duality

A table and a stream are two views of the same thing:

- A **stream of changes** (inserts, updates, deletes), applied in order,
  produces a **table**. Replaying a database's write-ahead log
  reconstructs the database.
- A **table** that changes over time can be turned into the **stream
  of its changes**. That is what change data capture (CDC) tools like
  Debezium do: they read a database's log and publish every row change
  to Kafka.

An append-only event stream (clicks) is the change stream of a table
that only ever grows. A CDC stream of `customers` is the change stream
of a table that gets updated.

### 9.2 Dynamic tables and continuous queries

Flink SQL builds on this: a stream is a **dynamic table**, a table
that changes over time. A SQL query over dynamic tables is a
**continuous query**: its result is another dynamic table, defined at
every moment as the result of the query over the input tables at that
moment. The result table's change stream is what the job emits.

This is the cleanest way to give a streaming query a meaning: *a
continuous query means the same as the batch query, evaluated at
every moment*. Windows, watermarks and append mode are then
optimizations and guarantees on top of that meaning: they say which
parts of the result table can still change.

### 9.3 Incremental view maintenance

To run a continuous query efficiently, you do not re-evaluate the batch
query at every moment. You compute, for each change to an input, the
corresponding change to the output. That is **incremental view
maintenance** (IVM), studied in databases since the 1980s and the
engine of systems like Materialize, RisingWave and Feldera. Part IV
explains how it works and how it could work for NQL.

### 9.4 Stream processing as IVM plus finality

With these concepts, stream processing can be summarized as:

> **Stream processing = IVM + knowing what is final + forgetting what
> is final.**

IVM keeps the result correct as input changes. Watermarks tell you
which parts of the result can no longer change, so they can be emitted
to append-only consumers and their state evicted. Checkpoints make the
whole thing survive failures. Part II proposes how each of these fits
NQL.

---

# Part II — NQL over streams

This part uses the repo's terms as defined in `docs/cardinality.md`,
`docs/scope.md` and `docs/lqp.md`: alignment, cardinality, axis, lift
and `LiftNode` (with its donor and `zip_depth`), enclosing context `K`,
pointwise, broadcast, input frame, projection. It defines three new
terms — *final*, *closed* and *closing condition* — in Chapter 11.

## 10. One query, one value

### 10.1 Streams in the catalog

A stream enters NQL the way a table does: as a catalog entry, read by
a `ScanNode`, with a row schema and an alignment for its rows.

<!-- book: caption="Catalog entries of two streams" label="lst:catalog-streams" -->
```text
catalog["clicks"] :
  struct{user: text, url: text, price: float, ts: timestamp}
    @ (C,)
catalog["shipments"] :
  struct{id: int, order_id: int, carrier: text, ts: timestamp}
    @ (S,)
```

What makes `clicks` a stream is not its type but three *source facts*
recorded with the catalog entry, outside any query:

1. **Change kind.** Append-only (an event stream: rows are only ever
   added, and a row never changes once added) or updating (a CDC
   stream of a database table: rows are inserted, updated and deleted,
   identified by a primary key).
2. **Event-time field.** Which field holds event time (`ts`), if any.
3. **Watermark strategy.** How the source's watermark is computed
   (bounded out-of-orderness of 5 seconds, say), and what happens to
   late rows (Chapter 18).

Keeping these out of the query text matters. The same query should run
in batch over a snapshot of `clicks` and in streaming over the live
`clicks`, and mean the same thing in both.

### 10.2 The meaning of a query over streams

**Proposal.** An NQL query over streams means, at every moment, the
value the reference executor would produce over the tables the
streams have filled so far. There is no separate streaming semantics.
This meaning is called the query's *denotation* below.

Flink SQL makes the same choice for dynamic tables (Chapter 9.2). It
has three consequences for NQL.

**Batch and streaming agree by definition**, as long as no input row
is dropped (late rows are the exception; see Issue 4 in Chapter 18).
Run the streaming job over a recorded input; at a consistent point
(the output for one input position, not a mix of two; Chapter 17.6),
take the inputs consumed so far, run the existing Python executor over
them as a batch, and compare the final parts of the output. The
executor in `nql/exec/` becomes the oracle for every streaming
runtime, optimization and rewrite.

This is not a new idea: Spark defines a streaming query as the batch
query over an unbounded input table, Flink SQL's dynamic tables
(Chapter 9.2) do the same, and DBSP, Differential Dataflow and
Materialize are defined by batch semantics too. Those systems also test against an oracle: Materialize and
Feldera compare their results with batch SQL engines. NQL's oracle
would live in the same repo, in the same language and with the same
semantics as the streaming runtime: an executable reference
evaluator, small enough to trust.

**Streaming is an execution strategy, not a dialect.** Windows are
not special syntax; they are `group` keys computed by ordinary
functions. Joins are correlated filters. What differs in streaming is
only *how* the value is computed (incrementally) and *what extra
facts* the runtime can prove about it (which parts are final).

**Processing time is outside the model.** A query that reads the wall
clock has no single meaning over a given input. It can still be
offered, but as a source fact (a field the source stamps on arrival)
rather than a function inside queries, so that the query itself stays
deterministic over its inputs.

### 10.3 The value at a moment and the eventual value

The value "at a moment" changes as input arrives. Most of it is not
interesting to a consumer until it stops changing. For a tumbling
window count, the count for `[10:00, 10:05)` at 10:03 is a partial
count. What the consumer usually wants is the count once every row of
that window has arrived.

To talk about "once every row has arrived" precisely, we need
watermarks in the semantics. Let each stream source `s` with an
event-time field have a current watermark `wm(s)`. Call a future input
**consistent with the watermarks** if it differs from the current
input only by changes each source still allows:

- an append-only source with event time may add rows whose event time
  is at or after `wm(s)`, and nothing else;
- an updating (CDC) source may insert, update or delete any row: its
  watermark, if it has one, says nothing about which existing rows
  may change;
- a source without event time may add any row;
- a static table does not change.

These are all the futures the sources still allow.

## 11. Final, closed, and closing conditions

### 11.1 Final

> **Final.** A part of the query's value is *final* at the current
> watermarks if it is the same in the value of every input consistent
> with the watermarks.

"A part" is a field of a row, or a whole row, or the membership of a
list (which rows it has). To name a row across different inputs we
need row identity (Chapter 13); for now, think of rows identified by
their key fields.

Some parts become final *early*, before everything they read is
complete, because the query is **monotonic** in what remains: with
append-only shipments, `count(shipped) = 0` is final as `false` as
soon as one shipment arrives, since no future can remove it. A planner
that knows which expressions only grow (counts and `any` over
append-only lists) can emit such parts without waiting. The rules
below ignore this; they are sound but not complete.

Final is a *semantic* property, defined by quantifying over all
futures. The runtime cannot check it directly. It needs a syntactic,
conservative way to establish it, and that is what closing conditions
are.

### 11.2 Closed

> **Closed.** A list in a row is *closed* when its membership is final:
> no row can be added to it or removed from it in any input consistent
> with the watermarks.

Closed says nothing about the fields of its rows; those can still
change if they depend on something open. A list is final when it is
closed and every one of its rows is final.

In the cardinality model, every list is one axis's list in one row of
the axes before it. In
`struct{user: text, w: struct{start: timestamp, end: timestamp}, value: struct{…} @ (V,)} @ (G,)`
(the output of a `group`), each group row has one `value` list, on the axis whose alignment is
`V`. "Is `value` closed for this group?" is a question about one row's
list on one axis.

### 11.3 Closing conditions

> **Closing condition.** A boolean expression that the planner derives
> for an LQP node that mints an alignment. It reads final fields of the
> row that each produced list belongs to (the row of the axes before
> it, at the moment the node produces the list) and the watermarks of
> the sources. Whenever it is true for a row, that row's list on the
> new axis is closed.

The condition reads the row the list belonged to when it was produced,
not whatever row the list sits in later. An alignment does not
identify its lists by itself, and a list can travel: `g.{vals: value}`
drops `w` from the row that holds the list, and a lift with
`zip_depth` 0 puts the same list into rows that never had a `w`. So
the values a condition reads (such as `w.end`) travel with the list,
as part of the key path of the row it belongs to (Chapter 13.1), and
the condition stays evaluable wherever the list goes.

`docs/cardinality.md` already reserves alignment metadata for facts
such as ordering flags and row-count estimates. A closing condition
could be recorded there for the planner's convenience, but it belongs
to the node that mints the alignment, and the planner derives it from
the query. Some examples, using the *hypothetical* window-assignment
function `tumble(ts, size)`, which returns `{start: timestamp, end: timestamp}`,
and *hypothetical* duration literals such as `5m` and `24h`:

<!-- book: caption="NQL: grouping clicks into 5-minute tumbling windows" label="lst:nql-tumble-group" -->
```nql
group(clicks, by: {user, w: tumble(ts, 5m)})
```

`group` mints alignment `G` for the groups and `V` for each group's
`value`. `clicks` is append-only, and the key is a final function of
each click. Every row in a group's `value` has `w.start <= ts < w.end`,
because that is how `tumble` assigns rows. Once `wm(clicks) >= w.end`,
no consistent future can add a row to that group. So:

<!-- book: caption="Closing condition of the `value` lists of a tumbling-window group" label="lst:closing-tumble" -->
```text
each `value` list (alignment V):  wm(clicks) >= w.end
the list of groups (alignment G): none — new groups can
                                  always appear
```

<!-- book: figure="figures/closing-condition.tikz" caption="A closing condition: the list of a group closes once the watermark passes the end of its window" label="fig:closing-condition" insert -->

<!-- book: caption="NQL: orders with their shipments within 24 hours" label="lst:nql-shipped" -->
```nql
orders.{o: it, id,
  shipped: shipments[order_id = o.id and ts >= o.ts
                     and ts < o.ts + 24h]}
```

The filter mints a fresh alignment `S'` for the `shipped` lists, one
list per order. `shipments` is append-only, so a shipment never changes once it
arrives, and every conjunct of the predicate is a final function of
the shipment and the order. The predicate bounds the shipment's event
time `ts` from above by `o.ts + 24h`, a final field of the order. So:

<!-- book: caption="Closing condition of the nested `shipped` list" label="lst:closing-shipped" -->
```text
each `shipped` list (alignment S'):  wm(shipments) >= o.ts + 24h
```

A closing condition is *sound* if it implies closed. It need not be
*complete*: the planner can fail to derive one for a list that is in
fact closed, at the cost of treating that list as open forever.

### 11.4 How finality propagates

The planner derives closing conditions and finality bottom-up through
the LQP. The rules below are a starting point, not a complete set.

They need one more fact per value: **event-time provenance**. A field
is the event time of a source not because it is called `ts`, but
because the planner can trace it back to the source's event-time field
through projections, renames, `flatten` and `group`, possibly with a
known offset (`o.ts + 24h`). A row of
`flatten(clicks.(hop(ts, …).{w: it, user, price}))` (`flatten` and
`hop` are *hypothetical* functions, defined in Chapter 15) has no `ts` field,
but its `w.end` is a known upper bound on the event time of the click
it came from, and that is what the rules use. Without provenance,
none of the conditions below can be derived.

<!-- book: caption="Finality rules per LQP node" label="tbl:finality-rules" widths="0.25 0.75" -->
| LQP node / construct | Finality rule |
| --- | --- |
| `ScanNode` of an append-only stream | Each row is final once it arrives (its fields never change, and it is never removed). The scan's list is never closed: rows can always be added. |
| `ScanNode` of an updating (CDC) stream | Rows are not final: any row may be updated or deleted. The list is never closed. |
| `ScanNode` of a static table | Everything is final. |
| Pointwise `BinaryExprNode`, scalar functions | The result is final when its operands are. |
| `FieldAccessNode` | Final when the accessed value is. |
| Projection | A row's field is final when its expression is. The output list is closed when the input list is. |
| `flatten` | The output list is closed when the outer list and every inner list are closed. Rows keep their finality and their event-time provenance. |
| Filter `xs[p]` | A row's *membership* is final when its membership in `xs` is final and `p` is final for it. The output list is closed when `xs` is closed and `p` is final for every row, or by the event-time bound rule below. |
| `group(xs, by: k)` | Each group's `value` is closed by the event-time bound rule below, or when `xs` is closed and every key is final. The list of groups is closed when `xs` is closed and every key is final. |
| Reducers (`count`, `sum`, …) | Final when every list level they fold is closed and every value they read is final. |
| `sort`, index `[i]`, slice | Final when the input list is closed and the sort keys and the selected rows' fields are final. |
| Whole-list functions (*hypothetical* `sessions`, `match`) | Need their own rules, stated with the function. Over an open list, a function can still produce closed parts, if it only looks at rows near each other in event time (Chapter 11.7). |
| `LiftNode` | The lifted value has the producer's finality, repeated in every donor row. Lifting an open list gives an open list in every row. |

**The event-time bound rule.** A filtered list `xs[p]`, or the `value`
list of one group of `group(xs, by: k)`, is closed when all of these
hold:

1. Every row of `xs` has final membership, and the fields that the
   bound, the key and the other conjuncts read are final, as all
   fields of an append-only source's rows are. (Other fields may still
   change: in the shipping report of Chapter 15.4, each order's
   `on_time` does, but the day group closes anyway.)
2. The list's rows have a final upper bound `c` on their event time.
   For a filter, one conjunct of `p` gives it (`ts < o.ts + 24h`); for a
   group, the key does (`w.end` for a `tumble` window).
3. For a filter, every other conjunct of `p` is final for every row
   that satisfies the bound; for a group, the key is final.
4. The source's watermark has passed the bound: `wm(source) >= c` for
   a strict bound `ts < c`, and `wm(source) > c` for `ts <= c`.

Conditions 1 and 3 are what make the bound meaningful. Without them,
counterexamples are easy: in `xs[ts < c and count(ys) > 0]` with `ys`
open, every row's membership flips when `ys` gets its first row, even
after `wm >= c`; and if `xs` is a CDC source, an existing row can be
updated into or out of the list at any time.

Closing conditions also aggregate. In the shipping report of
Chapter 15.4, each order's `shipped` closes at
`wm(shipments) >= o.ts + 24h`, and a day's group only holds orders with
`o.ts < day.end`. So once the group itself is closed, every `shipped`
in it is closed when `wm(shipments) >= day.end + 24h`. Deriving this
needs a rule: a per-row condition that is monotonic in a field bounded
by the group's key can be lifted to the group by substituting the
bound.

Two consequences are worth calling out.

**A list can be open while some of its rows are final.** The top-level
list of `group(clicks, by: {user, w: tumble(ts, 5m)}).{user, w, n: count(value)}`
is never closed — new windows keep appearing — but each row is final
once its `value` is closed. Append-mode output is exactly this: emit
each row of an open top-level list once it is final.

**A row can be in the value long before its membership is final.** In
`orders.{…, shipped: …}[count(shipped) = 0]`, an order's membership
depends on `count(shipped)`, which is final once `shipped` is closed.
Until then, the order is in the value at that moment (it has no
shipments *yet*) but its membership is not final. (By the monotonic
argument of 11.1, membership becomes final *early* in the other
direction: once a shipment arrives, the order is out for good.) An
append-mode alert sink waits for finality, so it fires once
`wm(shipments)` passes `o.ts + 24h`: the business rule, delayed by the
out-of-orderness allowance, and stalled if `shipments` goes quiet. An update-mode sink would instead show the order
immediately and retract it when a shipment arrives. The same query
gives both behaviours; the sink decides which it needs.

### 11.5 Sinks check finality

Each sink declares what it can accept:

- an **append sink** (a Kafka topic of alerts, files in a data lake)
  accepts only final rows, each emitted once;
- an **upsert sink** (a key-value store, a database table with a
  primary key, an upsert Kafka topic) accepts changes to rows
  identified by a key;
- a **retract sink** accepts any change.

The planner checks, at compile time, that the query's output meets the
sink's requirement: for an append sink, that the membership and the
fields of every top-level row eventually become final under some
closing condition. (A row whose membership becomes final as *out*,
like a shipped order in Chapter 15.4, is simply never emitted.) If not, the error names
the list and why it never closes:

<!-- book: caption="Planner error for an append sink over a list that never closes" label="lst:sink-error" -->
```text
error: append sink requires final rows, but `n` folds the
       `value` list, which has no closing condition: the group
       key {user} bounds no event-time field. Add a time window
       to the key, or use an upsert sink.
```

This is the NQL version of Flink's "sink doesn't support consuming
update changes", but stated in terms of the query and detected before
the job runs.

### 11.6 Watermarks are per source

A closing condition names the source whose watermark it depends on:
`wm(shipments)`, not a global watermark. A query reading several
streams therefore does not need one global watermark (as Spark uses),
nor the minimum of all inputs' watermarks at a join (as Flink uses);
a list closes as soon as the streams it depends on have advanced
enough. A list depending on several streams combines their conditions
with `and`.

This asks something of the runtime. Flink and Spark propagate a
single watermark per operator, the minimum over its inputs
(Chapter 4.3). An operator that only knows that minimum cannot tell
`wm(shipments)` from `wm(orders)`. A runtime for NQL would carry one
watermark per source to every operator (a vector of watermarks, which
is what Differential Dataflow's frontiers already generalize;
Chapter 16.7). With only the minimum, every closing condition remains
sound, because the minimum is never ahead of any source, but lists
close later, and the claims in this book that NQL can emit or evict
earlier than Flink no longer hold.

### 11.7 Sessions are the hard case

Session windows (Chapter 3.4) do not fit `group`, whose key is a
per-row argument computed from each row alone, because a row's session
depends on its neighbours. They need a whole-list function,
*hypothetical* here:

<!-- book: caption="NQL: the hypothetical `sessions` function" label="lst:nql-sessions-sig" -->
```nql
sessions(xs, at: ts, gap: 30m)
  -- : list of {start, end, events: list of xs's element}
```

Within one key's list, `sessions` sorts by `ts` and splits wherever
consecutive rows are `gap` or more apart. (Systems differ on rows
exactly `gap` apart; Flink, for one, puts them in the same session.
Either choice works if it is stated.) As in Flink and Spark, a
session's `end` is its last event time plus `gap` (the time at which
the session ends for lack of activity), and `start` is its first event
time. A row with `ts < end` would join the session, so:

<!-- book: caption="Closing condition of a session's `events`" label="lst:closing-sessions" -->
```text
closing condition of a session's `events`:  wm >= end
```

This needs its own rule, because `sessions` runs over a list that is
never closed (a user's clicks). It is sound because `sessions` looks
only at rows within `gap` of each other: once `wm >= end`, no future
row can join this session, and no future row can change the split
before it.

But `start` and `end` are not final before then: a late row can extend
a session, or bridge two sessions into one. So the *identity* of a
session row (its key, naturally its `start`) is not stable before it
is final. Update-mode output of sessions therefore needs to delete one
or two session rows and insert a merged one, which a consumer keyed by
`start` sees as deletes plus an insert.

Flink and Spark do not do this. Spark does not support update mode for
`session_window`; Flink's session window TVF is append-only; and late
firings of Flink's DataStream session windows emit the merged session
without retracting the sessions emitted before the merge. Correct
update-mode sessions would be something NQL's definitions give and
those systems do not.

## 12. State, derived from the query

### 12.1 What a list costs

Whenever a list is open, the runtime must be able to compute future
versions of everything that reads it. What it must remember depends on
*what the query reads*, not on the list itself:

<!-- book: caption="State per open list, by how the query reads the list" label="tbl:list-state" widths="0.45 0.55" -->
| What the query reads from an open list `value` | State per list |
| --- | --- |
| `count(value)`, `sum(value.x)`, `avg(value.x)` | an accumulator (count, sum); supports retraction |
| `min(value.x)`, `max(value.x)` | the current extreme if `value` only grows; a multiset of `x` if rows can be retracted |
| `sort(value, by: k)[:n]` (`[:n]`, the first `n` elements, is *hypothetical*: slices are punted) | the top `n` rows if `value` only grows; all rows if rows can be retracted |
| a filter `value[p]` that is then reduced, where `p` is final for each row when it arrives | the reducer's state, updated only for rows passing `p` |
| a filter `value[p]` whose `p` can still change for a row | the reducer's state, plus whatever `p` needs per row until it is final |
| `value` itself, or anything else | the rows of `value` |

So `group(clicks, by: {user, w: tumble(ts, 5m)}).{user, w, n: count(value)}`
stores one integer per open `(user, w)` group, never the clicks.

This requires the planner to fuse `group` with the reducers over its
`value`. Today the LQP builder produces the literal AST-built form
with no optimization passes (`docs/lqp.md`), and a `group` node
produces its `value` lists in full. For batch, fusing is an
optimization. For streaming, it is the difference between bounded and
unbounded state, so a streaming planner cannot do without it.

### 12.2 Lifts and joins

The second source of state is the lift of a whole table into rows.
"Outer names denote whole values" (`docs/2026-11-10 language
evolution.md`): inside `orders.{o: it, shipped: shipments[order_id = o.id]}`,
`shipments` is the whole `shipments` list, broadcast to every order
row through a `LiftNode` with `zip_depth` 0, then filtered per row.

Executed literally, every order row holds every shipment: the state is
the product of both streams. A streaming planner must rewrite a
filter over a lifted list into an indexed join, with an index on each
side (Chapter 16.4):

- an **equality** `order_id = o.id` between a field of the lifted
  list's rows and a field of the donor row becomes two indexes. An
  index of shipments by `order_id` serves an *arriving order*: probe it
  with `o.id` to fill that order's `shipped`. An index of orders by
  `id` serves an *arriving shipment*: probe it with the shipment's
  `order_id` to find the one order whose `shipped` list changes.
- **time bounds** on both sides allow eviction. The upper bound
  `ts < o.ts + 24h` closes each order's `shipped` at
  `wm(shipments) >= o.ts + 24h`; after that no shipment can change it,
  and the order can leave the orders index. The lower bound
  `ts >= o.ts` lets shipments leave the shipments index: a future
  order has `o.ts >= wm(orders)`, so a shipment with
  `ts < wm(orders)` can match no future order. Orders that are
  already stored found it through the orders index when it arrived.
  This is the two-sided reasoning of interval joins (Chapter 7.2).

The two indexes are not the only state. Each open `shipped` list also
holds whatever the query reads from it (Chapter 12.1): only a counter
if the query reads `count(shipped)`, the matching shipments themselves
if it outputs the list. That state goes with the order.

This is decorrelation, the classic rewrite of correlated subqueries
into joins. In NQL it is a rewrite of a filter over a `LiftNode`.
Without both the equality and the time bound, the state is unbounded,
and the planner can say so:

<!-- book: caption="Planner warning for a join without a time bound" label="lst:unbounded-join-warning" -->
```text
warning: in `shipped`, the list `shipments` is broadcast into
         every row of `orders` and filtered by `order_id = o.id`;
         no time bound on `shipments.ts`, so every order and
         every shipment is kept forever.
```

Whether this is a warning or an error is a policy choice: for CDC
tables of bounded size it is often acceptable (Chapter 7.1).

### 12.3 Eviction

State for a list can be dropped once:

1. the list is closed and everything that reads it is final, **and**
2. the final results have been emitted to every sink that needs them.

A stream row can leave an index once no list that is still open, or
not yet produced, can include it. Lists of rows that have not arrived
yet are ruled out only by a bound against another source's watermark
(the lower bound in 12.2). For a tumbling window aggregation, all of
this happens when the watermark passes the window's end. For the
interval join, an order and its `shipped` state go when
`wm(shipments)` passes `o.ts + 24h`, and a shipment leaves the
shipments index when `wm(orders)` passes its `ts`.

## 13. Changelogs of nested values

### 13.1 Rows need identity

Retracting a row requires saying which row. Alignments are
compile-time tokens with no runtime payload (`docs/cardinality.md`),
and NQL's rows carry no identity today (whether lists are ordered or
bags is itself punted in the evolution doc). A streaming (or IVM)
runtime needs an **identity key** for every axis.

"Key" has several meanings in this document, so to be explicit: the
*partitioning key* of keyed state (Chapter 6) decides which machine
holds a row's state; a *group key* is the `by:` value of `group`; a
*primary key* is declared by a source; an *identity key*, the subject
of this section, names one row of one axis's list so that a change
can say which row it changes. The identity key is often derived from
the other three.

<!-- book: caption="Identity key per source of an axis" label="tbl:identity-keys" widths="0.45 0.55" -->
| Where the axis comes from | Key |
| --- | --- |
| `ScanNode` of an updating stream or table | the primary key |
| `ScanNode` of an append-only stream | a source-assigned id (such as Kafka partition and offset), or the row's value with a multiplicity |
| `group(xs, by: k)` — the groups | the value of `k` |
| `group` — each group's `value` | the key of the row in `xs` |
| filter, projection | the input row's key |
| lifted list in a donor row | the producer row's key, within the donor row's key |
| `sessions` | the session's `start` (unstable until final; see 11.7) |
| `flatten(xs)` | the pair (outer row's key, inner row's key) |
| `hop` expansion (Chapter 15.1) | the pair (click's key, window) |

A row deep in a nested value is then named by a **key path**: the key
on each axis from the outside in, written here as
`customers⟨7⟩.orders⟨42⟩.items⟨"SKU-1"⟩`. (Angle brackets, because
`customers[7]` already means the eighth element in NQL.)

The node that mints an alignment decides the identity key of the rows
on the new axis, as it decides their lists' closing condition
(Chapter 11.3). The key path of the row a list belongs to also
carries the values the list's closing condition reads, such as
`w.end`, so the condition stays evaluable wherever the list is moved.

A key path changes when a row moves. If order 42 is reassigned from
customer 7 to customer 8, its path changes from
`customers⟨7⟩.orders⟨42⟩` to `customers⟨8⟩.orders⟨42⟩`. Every change
under it moves too: the order and each of its items is deleted under
the old path and inserted under the new one.

### 13.2 Path-addressed changes

A change to a nested value is a changelog entry at a key path:

<!-- book: caption="Path-addressed changelog entries for a nested value" label="lst:path-changes" -->
```text
+I  customers⟨7⟩.orders⟨42⟩.items⟨"SKU-9"⟩
      {sku: "SKU-9", qty: 1, price: 12.0}
-U  customers⟨7⟩.orders⟨42⟩.status   "paid"
+U  customers⟨7⟩.orders⟨42⟩.status   "shipped"
-D  customers⟨7⟩.orders⟨40⟩
```

That is a natural fit for document sinks that support partial updates
(MongoDB's update operators with array filters, Elasticsearch partial
updates), and it can always be coarsened: a sink that only accepts
whole documents receives a `+U` of `customers⟨7⟩` whenever anything
inside it changes. Flat relational sinks receive one table per axis,
keyed by the key path (the *shredded* form: one flat table per level
of nesting, each row keyed by its full key path; Chapter 17).

### 13.3 Lists without keys

When rows truly have no key (a list of numbers, `customers.orders.total`),
a list is a multiset of values, and a change is "one more `50.0`" or
"one fewer `50.0`". That is how IVM systems such as DBSP represent all
relations (*Z-sets*, Chapter 16.2). Sorted lists are harder: inserting
an element shifts the position of every later element. An index into a
sorted list (`sort(xs, by: t)[0]`) is cheap to maintain while elements
are only inserted; a deletion of the selected element needs the next
one, so the whole sorted list must be kept. A positional key is never
cheap.

## 14. Checkpoints in NQL

The checkpointing algorithms of Chapter 8 do not depend on the query
language. A runtime executing an NQL plan would inject barriers at
sources and snapshot state as Flink does, or run micro-batches with
offset and commit logs as Spark does. These algorithms work on the
physical operators a plan is compiled to, not on LQP nodes directly.

Where NQL can do better than Flink and Spark is in what a checkpoint
*is* and how it survives changes to the query.

### 14.1 State is a typed NQL value

Every piece of state in Chapter 12 is an NQL value with a known type:
the accumulators of `count(value)` per group form a list of
`{user, w, n}`; a buffered `value` is a list of clicks; an index for a
lifted list is that list, grouped by the index key. A checkpoint can
therefore be presented as an NQL catalog: one entry per stateful node,
with a type the annotator understands. You could query a checkpoint
with NQL to answer "which sessions are open for user 42?", which in
Flink needs the State Processor API and Java.

### 14.2 State identity from names

Flink matches state across job versions by operator `uid`; Flink SQL
generates operators and their ids, so most query changes lose state.
NQL can identify a stateful node by **where its value appears in the
query's result**: the field path, such as `top` or `shipped`, plus
what the node computes. Changing an unrelated field keeps every other
node's identity. Today LQP nodes have no identity beyond Python object
identity; a streaming plan would need a stable, name-based identity
instead.

This is not a full answer. Some stateful nodes appear in no output
field (a reducer inside a filter predicate, a node shared by two
fields), and they need a path through the expression, which is less
stable. Renaming a field would, naively, lose its state, so renames
need to be recognized as such (by comparing the old and new plans).

### 14.3 Rebuilding state by replay

Closing conditions say how far back in each input the state of each
node can reach: a 1-hour tumbling window needs at most 1 hour (plus
allowed lateness) of input; an interval join with a 24-hour bound
needs 24 hours of both sides. When a query changes in a way that
makes old state unusable, the planner knows how much input to replay
to rebuild the new query's state, and can tell the user, instead of
either silently dropping state or demanding a hand-written migration.
For the shipping SLA of Chapter 15.4, an order's state lives until 24
hours after its `ts`, so rebuilding needs the last 24 hours of
`orders` and `shipments` in event time, plus the out-of-orderness
allowance; since replay reads input by position (Kafka offsets), not
by event time, it must start early enough that every row with an
event time in that span is read. Where the input is retained long
enough (Kafka retention, a lakehouse table), a changed query can
bootstrap itself.

Replay recomputes results that were already final and emitted, so the
runtime must suppress output up to the point where the old job
stopped, or the sink must be idempotent (Chapter 8.5).

### 14.4 Checkpoints can be validated

Because the query has a reference meaning (Chapter 10.2), the state at
a checkpoint is a function of the input consumed up to the checkpoint.
A test harness can recompute it with the reference executor over that
input prefix and compare. This checks the incremental runtime, not
just the final output.

---

# Part III — Workloads

## 15. Seven business problems

Each section has the same structure: the business problem, a solution
in Flink (DataStream API, Flink SQL, or both), a solution in Spark
Structured Streaming, a proposed NQL query, and a discussion.

The NQL queries use the agreed syntax of
`docs/2026-11-10 language evolution.md` (`.{ }`, `.( )`, `[ ]`, `it`,
functions instead of methods, `group(xs, by: {…})` with its `value`
field, `sort(xs, by: …)`, `desc(…)`), plus these *hypothetical*
additions:

<!-- book: caption="Hypothetical functions and literals used in the workloads" label="tbl:hypothetical-functions" widths="0.35 0.65" -->
| Hypothetical | Meaning |
| --- | --- |
| `5m`, `1h`, `24h`, `1d` | duration literals; `timestamp ± duration` is a timestamp |
| `tumble(ts, size)` | the tumbling window containing `ts`: `{start, end}` |
| `hop(ts, size:, slide:)` | the list of hopping windows containing `ts` |
| `sessions(xs, at:, gap:)` | `xs` split into sessions: a list of `{start, end, events}` |
| `flatten(xs)` | a list of lists concatenated into one list |
| `xs[:n]` | the first `n` elements (slices are punted in the evolution doc) |

The sources are streams in the catalog, with the source facts of
Chapter 10.1 (change kind, event-time field, watermark strategy)
declared there, not in the queries.

### 15.1 Clicks and revenue per user per 5 minutes (tumbling window)

**Problem.** An online shop wants, for each user and each 5-minute
period, the number of clicks and the revenue from purchases in that
period. (Each click carries a `price`, which is 0 for clicks that are
not purchases, so revenue is the sum of `price` over all clicks.) The result feeds a fraud model (sudden bursts) and a real-time
dashboard. Clicks come from browsers and phones through Kafka and can
be up to 30 seconds out of order; a few arrive minutes late.

**Flink, DataStream API.**

<!-- book: caption="Flink DataStream: clicks and revenue per user per 5-minute window" label="lst:flink-ds-tumble" -->
```java
StreamExecutionEnvironment env =
    StreamExecutionEnvironment.getExecutionEnvironment();
env.enableCheckpointing(60_000);    // checkpoint every minute

KafkaSource<Click> source = KafkaSource.<Click>builder()
    .setBootstrapServers(brokers)
    .setTopics("clicks")
    .setValueOnlyDeserializer(new ClickDeserializer())
    .build();

WatermarkStrategy<Click> watermarks = WatermarkStrategy
    // 30 s out of order
    .<Click>forBoundedOutOfOrderness(Duration.ofSeconds(30))
    .withTimestampAssigner(
        (click, kafkaTs) -> click.ts.toEpochMilli())
    // idle partitions don't stall
    .withIdleness(Duration.ofMinutes(1));

OutputTag<Click> lateClicks = new OutputTag<>("late-clicks") {};

SingleOutputStreamOperator<UserWindowStats> stats = env
    .fromSource(source, watermarks, "clicks")
    .keyBy(click -> click.user)
    .window(TumblingEventTimeWindows.of(Duration.ofMinutes(5)))
    // late firings for 2 more minutes
    .allowedLateness(Duration.ofMinutes(2))
    // later than that: side output
    .sideOutputLateData(lateClicks)
    .aggregate(new CountAndRevenue(), new AttachWindow());

// must upsert by (user, windowStart)
stats.sinkTo(statsSink);
stats.getSideOutput(lateClicks).sinkTo(lateSink);
```

`CountAndRevenue` is an `AggregateFunction<Click, Acc, Acc>`: it keeps
an accumulator `{count, revenue}` per window and never stores clicks.
`AttachWindow` is a `ProcessWindowFunction` that receives the final
accumulator and adds the window's start and end, which the aggregate
function does not see.

Because of `allowedLateness`, a window can fire more than once: once
at the watermark, then again for each late click within 2 minutes.
The sink must therefore treat `(user, windowStart)` as a key and
overwrite.

**Flink SQL.**

<!-- book: caption="Flink SQL: clicks and revenue per user per 5-minute window" label="lst:flink-sql-tumble" -->
```sql
CREATE TABLE clicks (
  user_id STRING,
  url     STRING,
  price   DECIMAL(10, 2),
  ts      TIMESTAMP(3),
  WATERMARK FOR ts AS ts - INTERVAL '30' SECOND
) WITH ('connector' = 'kafka', 'topic' = 'clicks',
        'format' = 'json' /* … */);

SELECT window_start, window_end, user_id,
       COUNT(*)   AS n,
       SUM(price) AS revenue
FROM TABLE(TUMBLE(TABLE clicks, DESCRIPTOR(ts),
                  INTERVAL '5' MINUTES))
GROUP BY window_start, window_end, user_id;
```

`TUMBLE` is a *windowing table-valued function*: it adds
`window_start` and `window_end` columns to each row, and grouping by
them is recognized by the planner as a window aggregation. The result
is insert-only: each window is emitted once, when the watermark passes
its end. Late rows are dropped; window TVF aggregations do not support
allowed lateness.

**Spark Structured Streaming** (PySpark).

<!-- book: caption="Spark Structured Streaming: clicks and revenue per user per 5-minute window" label="lst:spark-tumble" -->
```python
from pyspark.sql.functions import (col, count, from_json, sum,
                                   window)

clicks = (spark.readStream.format("kafka")
          .option("kafka.bootstrap.servers", brokers)
          .option("subscribe", "clicks")
          .load()
          .select(from_json(col("value").cast("string"),
                            click_schema).alias("c"))
          .select("c.*"))

stats = (clicks
         .withWatermark("ts", "2 minutes")
         .groupBy(window("ts", "5 minutes"), "user_id")
         .agg(count("*").alias("n"),
              sum("price").alias("revenue")))

(stats.writeStream
      # emit each window once, when final
      .outputMode("append")
      .format("delta")
      .option("checkpointLocation", "/chk/clicks_5m")
      .trigger(processingTime="30 seconds")
      .start("/tables/clicks_5m"))
```

Spark's watermark is "maximum event time seen, minus 2 minutes",
computed at the end of each micro-batch and used from the next one.
In append mode a window is emitted in the first micro-batch after the
watermark passes its end; rows older than the watermark may be
dropped. (`trigger(processingTime=…)` sets how often a micro-batch
runs; it is not the window trigger of Chapter 5.1.) Changing
`outputMode` to `"update"` would instead emit a
window's current counts in every micro-batch in which it changed.

**NQL.**

<!-- book: caption="NQL: clicks and revenue per user per 5-minute window" label="lst:nql-tumble" -->
```nql
group(clicks, by: {user, w: tumble(ts, 5m)})
  .{user, w, n: count(value), revenue: sum(value.price)}
```

`group` makes one row per `(user, w)` pair; each row's `value` is the
list of that user's clicks in that window (without `user`, which the
key already carries). The projection over the groups computes the
count and the sum of prices.

**Discussion.**

- *Same meaning in batch and streaming.* Over a day of recorded clicks,
  the batch executor produces the same rows the streaming job emits,
  provided no click was dropped as late (Chapter 18, Issue 4).
  There is no `TUMBLE` table function and no special window syntax:
  `tumble`, a window-assignment function, is an ordinary scalar
  function of `ts`, and the window is a group key like any other.
- *Finality is inferred.* The planner derives the closing condition
  `wm(clicks) >= w.end` for each group's `value` (Chapter 11.3), so
  `n` and `revenue` become final when the watermark passes the
  window's end, and an append sink is accepted.
- *State is inferred.* Because the query reads `value` only through
  `count` and `sum`, the planner keeps one accumulator per open group,
  like Flink's `AggregateFunction` (Chapter 12.1).
- *Watermarks and lateness are not in the query.* In Flink SQL they
  are in the table DDL; in Spark in the query (`withWatermark`); in
  NQL they are source facts in the catalog.

*Hopping windows.* A row belongs to several hopping windows, so a
`group` with a single key per row does not directly express them. In
NQL the nesting does it: compute each click's list of windows, make
one row per (click, window), and flatten.

<!-- book: caption="NQL: hopping windows by expanding each click into its windows" label="lst:nql-hop" -->
```nql
group(
  flatten(clicks.(
    hop(ts, size: 10m, slide: 5m).{w: it, user, price})),
  by: {user, w})
  .{user, w, n: count(value), revenue: sum(value.price)}
```

Inside `clicks.( … )`, `hop(…)`, another window-assignment
function, is evaluated once per click and returns that click's windows; `.{w: it, user, price}` runs once per
window, and `user` and `price` resolve to the enclosing click's
fields. Flink and Spark do the same expansion internally (`HOP`,
`window(ts, size, slide)`). The flattened rows have no `ts` field;
the closing condition `wm(clicks) >= w.end` still holds, because the
planner knows from event-time provenance (Chapter 11.4) that each
row's `w.end` bounds the event time of the click it came from.

### 15.2 Trending pages: top 10 per hour (window top-N)

**Problem.** A news site shows "trending now": the 10 most viewed
pages in each hour. Each hour's list is pushed to the home page and
archived. Editors also want a provisional list during the hour.

**Flink SQL.** Flink recognizes a pattern called *window top-N*: a
window aggregation, then `ROW_NUMBER()` per window, then a filter on
the row number.

<!-- book: caption="Flink SQL: window top-N of pages per hour" label="lst:flink-sql-topn" -->
```sql
SELECT window_start, window_end, url, n, rn
FROM (
  SELECT *, ROW_NUMBER() OVER (
           PARTITION BY window_start, window_end
           ORDER BY n DESC) AS rn
  FROM (
    SELECT window_start, window_end, url, COUNT(*) AS n
    FROM TABLE(TUMBLE(TABLE clicks, DESCRIPTOR(ts),
                      INTERVAL '1' HOUR))
    GROUP BY window_start, window_end, url
  )
)
WHERE rn <= 10;
```

The output is flat and insert-only: 10 rows per hour, each with a
rank. To get one row per hour with the list, a further aggregation is
needed, and SQL array aggregation does not guarantee element order, so
the rank must travel with each element. The provisional list during
the hour is a different query (a non-windowed top-N over an updating
aggregate, whose output is a retracting stream).

**Flink, DataStream API.** The classic "hot items" pattern has two
stages:

<!-- book: caption="Flink DataStream: trending pages in two stages" label="lst:flink-ds-topn" -->
```java
// Stage 1: views per url per hour.
DataStream<UrlCount> counts = clicks
    .keyBy(c -> c.url)
    .window(TumblingEventTimeWindows.of(Duration.ofHours(1)))
    // emits (url, windowEnd, n)
    .aggregate(new CountViews(), new EmitUrlCount());

// Stage 2: collect each hour's counts, rank them when the hour
// is complete.
counts.keyBy(uc -> uc.windowEnd)
      .process(new TopN(10));

class TopN extends KeyedProcessFunction<Long, UrlCount, HourTop> {
  private transient ListState<UrlCount> buffer;
  private final int n;
  TopN(int n) { this.n = n; }

  @Override public void open(OpenContext ctx) {
    buffer = getRuntimeContext().getListState(
        new ListStateDescriptor<>("buffer", UrlCount.class));
  }

  @Override
  public void processElement(UrlCount uc, Context ctx,
                             Collector<HourTop> out)
      throws Exception {
    buffer.add(uc);
    // All counts of this hour have arrived once the watermark
    // passes windowEnd.
    ctx.timerService().registerEventTimeTimer(uc.windowEnd);
  }

  @Override
  public void onTimer(long ts, OnTimerContext ctx,
                      Collector<HourTop> out)
      throws Exception {
    List<UrlCount> all = new ArrayList<>();
    buffer.get().forEach(all::add);
    all.sort(Comparator
        .comparingLong((UrlCount uc) -> uc.n).reversed());
    out.collect(new HourTop(ctx.getCurrentKey(),
        all.subList(0, Math.min(n, all.size()))));
    buffer.clear();
  }
}
```

Stage 2 relies on an ordering fact that is easy to get wrong: the
window results of stage 1 for an hour are emitted when the watermark
passes the hour's end, so they reach stage 2 before the watermark that
fires its timer.

**Spark Structured Streaming.** Spark does not support `ROW_NUMBER()`
(or other non-time window functions) in streaming queries. The usual
solution is to compute the counts in append mode and rank each
micro-batch's newly final windows with a batch query in
`foreachBatch`:

<!-- book: caption="Spark Structured Streaming: trending pages with `foreachBatch`" label="lst:spark-topn" -->
```python
from pyspark.sql import Window
from pyspark.sql.functions import col, count, row_number, window

counts = (clicks
          .withWatermark("ts", "5 minutes")
          .groupBy(window("ts", "1 hour").alias("w"), "url")
          .agg(count("*").alias("n")))

def write_top10(batch_df, batch_id):
    by_hour = Window.partitionBy("w").orderBy(col("n").desc())
    (batch_df.withColumn("rn", row_number().over(by_hour))
             .where("rn <= 10")
             .write.format("delta")
             # idempotent write
             .option("txnAppId", "trending")
             .option("txnVersion", batch_id)
             .mode("append").save("/tables/trending"))

(counts.writeStream.outputMode("append")
       .foreachBatch(write_top10)
       .option("checkpointLocation", "/chk/trending")
       .start())
```

This is correct only because, in append mode, every count of an hour
becomes final in the same micro-batch (the one in which the watermark
passes the hour's end), so each batch holds complete hours. The
`txnAppId`/`txnVersion` options make the Delta write idempotent when a
micro-batch is replayed after a failure.

**NQL.**

<!-- book: caption="NQL: trending pages per hour" label="lst:nql-topn" -->
```nql
group(clicks, by: {w: tumble(ts, 1h)}).{w,
  top: sort(group(value, by: {url}).{url, n: count(value)},
            by: desc(n))[:10]}
```

One row per hour. Inside it, `value` is the hour's clicks; grouping
them by `url` and counting gives the views per page; `sort` and `[:10]`
keep the ten largest. The inner `.{url, n: count(value)}` runs over the
inner groups, so its `value` is that page's clicks in that hour.

With ties at tenth place, `[:10]` picks arbitrarily, in NQL as in
Flink and Spark, and a streaming run may disagree with the reference
executor. Adding a tie-breaker (`by: {desc(n), url}`, once compound
sort keys exist) makes the result deterministic.

**Discussion.**

- *The result has the shape the business asked for*: one row per hour
  with its list. In Flink SQL and in Spark the list is rebuilt from
  ranked flat rows. In NQL a `group` inside a `group` is ordinary
  composition, and the two-stage structure of the DataStream job is
  the plan the planner derives from it.
- *Finality.* The outer `value` closes at `wm(clicks) >= w.end`.
  `group(value, …)` over a closed list has closed groups (Chapter 11.4),
  so every `n` is final then, and so are `sort` and `[:10]`. The whole
  row is final at the end of the hour.
- *State.* The planner fuses the inner `group` with `count`: one
  counter per (hour, url). `sort(…)[:10]` runs once, when the hour
  closes. That is the DataStream job's state, derived instead of
  written.
- *The provisional list is the same query.* An update-mode sink keyed
  by `w` receives the current top 10 as it changes during the hour.
  Here an append-only input does not make `top` append-only: a page
  can enter the top 10 and push another out, so update mode needs the
  counts of all pages of the hour, not only the top 10.

### 15.3 Sessionization

**Problem.** A streaming-video service wants one record per viewing
session: user, start, end, number of page views, the path of pages in
order, and whether the session ended in a purchase. A session ends
after 30 minutes without activity. Sessions with an item in the cart
but no purchase trigger an "abandoned cart" email.

**Flink, DataStream API.**

<!-- book: caption="Flink DataStream: sessionization" label="lst:flink-ds-sessions" -->
```java
DataStream<SessionStats> sessions = clicks
    .keyBy(c -> c.user)
    .window(EventTimeSessionWindows
        .withGap(Duration.ofMinutes(30)))
    .aggregate(new SessionAgg(), new AttachSession());
```

`SessionAgg` must implement `merge(Acc a, Acc b)`: Flink assigns each
click a provisional window `[ts, ts + 30 min)` and merges overlapping
windows, merging their accumulators. The page path in order cannot be
a small accumulator; it needs either a `ProcessWindowFunction` that
receives all of the session's clicks (buffered in state), or an
accumulator holding a list of `(ts, url)` that is sorted on emit.

**Flink SQL.** Recent Flink versions (1.19+) have a session window
TVF; earlier versions use the legacy `GROUP BY SESSION(ts, INTERVAL …)`
syntax.

<!-- book: caption="Flink SQL: sessionization" label="lst:flink-sql-sessions" -->
```sql
SELECT window_start, window_end, user_id,
       COUNT(*) AS pages,
       MAX(CASE WHEN url = '/checkout/done'
                THEN 1 ELSE 0 END) = 1 AS purchased
FROM TABLE(SESSION(TABLE clicks PARTITION BY user_id,
                   DESCRIPTOR(ts), INTERVAL '30' MINUTES))
GROUP BY window_start, window_end, user_id;
```

The ordered path of pages is awkward: a string or array aggregation
over the group does not guarantee order.

**Spark Structured Streaming** (3.2+).

<!-- book: caption="Spark Structured Streaming: sessionization" label="lst:spark-sessions" -->
```python
from pyspark.sql.functions import (array_sort, col, collect_list,
                                   count, expr, max,
                                   session_window, struct)

sessions = (clicks
            .withWatermark("ts", "10 minutes")
            .groupBy(session_window("ts", "30 minutes"),
                     "user_id")
            .agg(count("*").alias("pages"),
                 max(expr("url = '/checkout/done'"))
                     .alias("purchased"),
                 array_sort(collect_list(struct("ts", "url")))
                     .alias("path")))
```

`collect_list` gives no order either, so the path collects
`(ts, url)` structs and sorts them, which orders by `ts` first. In
append mode a session is emitted once the watermark passes its end
(last click plus gap).

**NQL.**

<!-- book: caption="NQL: sessionization" label="lst:nql-sessions" -->
```nql
flatten(group(clicks, by: {user}).(
  sessions(value, at: ts, gap: 30m).{user, start, end,
    pages: count(events),
    path: sort(events, by: ts).url,
    purchased: any(events.url = "/checkout/done"),
    abandoned: any(events.url = "/cart")
               and not any(events.url = "/checkout/done")}))
```

For each user, `sessions` splits that user's clicks into sessions;
`.{ … }` runs once per session, where `start`, `end` and `events` are
the session's fields and `user` resolves to the enclosing group row's
`user`. `flatten` turns the per-user lists into one list of sessions,
the shape an append sink wants. `events.url = "/cart"` lifts the
comparison over the list and `any` folds it.

The abandoned-cart emails are a filter on the same value:

<!-- book: caption="NQL: abandoned-cart sessions" label="lst:nql-abandoned" -->
```nql
… [abandoned].{user, start, end}
```

**Discussion.**

- *Expressiveness.* The ordered path and every per-session measure are
  ordinary expressions over the session's `events` list. Nothing
  depends on an aggregate function happening to preserve order.
- *Finality and identity.* A session's `events` closes when
  `wm(clicks) >= end`, where `end` is the last click plus the gap
  (Chapter 11.7). Until then, a late click
  can extend the session or merge it with the next one. In append mode
  this is invisible: each session is emitted once, final, as in Flink
  and Spark. In update mode, merging means deleting two session rows
  and inserting one; the session's key (`start`) is unstable until
  final. Neither Flink nor Spark emits those deletes (Chapter 11.7);
  in NQL they follow from the definitions.
- *State.* `path` reads the whole `events` list, so the planner must
  buffer the session's clicks. Without `path`, `count` and `any` would
  need only accumulators (with a merge function, because sessions
  merge). The query states what costs what.
- *Language design.* `sessions` is a whole-list function. The evolution doc
  anticipates whole-list functions used through the pipe ("Windows
  will be redesigned later as whole-list operations used through the
  pipe"); stream windows would be a new use of them, distinct from
  SQL-style `OVER` window functions. Streaming is a concrete reason
  to design it.

### 15.4 Shipping SLA: orders not shipped within 24 hours (interval join)

**Problem.** An e-commerce company promises that paid orders ship
within 24 hours. Operations wants an alert for each order that has not
shipped 24 hours after payment, and a daily report of on-time shipping
per warehouse. Orders and shipments are two event streams. A shipment
can arrive in the stream before its order (different systems,
different delays).

**Flink, DataStream API.** A keyed co-process function with timers:

<!-- book: caption="Flink DataStream: shipping SLA with a co-process function and timers" label="lst:flink-ds-sla" -->
```java
orders.connect(shipments)
      .keyBy(o -> o.id, s -> s.orderId)
      .process(new ShippingSla());

class ShippingSla
    extends KeyedCoProcessFunction<Long, Order, Shipment, Alert> {
  private transient ValueState<Order> order;
  private transient ValueState<Boolean> shipped;
  private transient ListState<Long> earlyShipTs;

  private static boolean within24h(Order o, long t) {
    return t >= o.ts
        && t < o.ts + Duration.ofHours(24).toMillis();
  }

  @Override public void open(OpenContext ctx) {
    order = getRuntimeContext().getState(
        new ValueStateDescriptor<>("order", Order.class));
    shipped = getRuntimeContext().getState(
        new ValueStateDescriptor<>("shipped", Boolean.class));
    earlyShipTs = getRuntimeContext().getListState(
        new ListStateDescriptor<>("earlyShipTs", Long.class));
  }

  @Override
  public void processElement1(Order o, Context ctx,
                              Collector<Alert> out)
      throws Exception {
    order.update(o);
    for (Long t : earlyShipTs.get()) {
      if (within24h(o, t)) shipped.update(true);
    }
    ctx.timerService().registerEventTimeTimer(
        o.ts + Duration.ofHours(24).toMillis());
  }

  @Override
  public void processElement2(Shipment s, Context ctx,
                              Collector<Alert> out)
      throws Exception {
    Order o = order.value();
    if (o == null) {
      // shipment before order: remember its ts, expire later;
      // processElement1 checks it against the order's bound
      earlyShipTs.add(s.ts);
      ctx.timerService().registerEventTimeTimer(
          s.ts + Duration.ofHours(24).toMillis());
    } else if (within24h(o, s.ts)) {
      shipped.update(true);
    }
  }

  @Override
  public void onTimer(long ts, OnTimerContext ctx,
                      Collector<Alert> out)
      throws Exception {
    Order o = order.value();
    if (o != null
        && ts == o.ts + Duration.ofHours(24).toMillis()
        && !Boolean.TRUE.equals(shipped.value())) {
      out.collect(new Alert(o));
    }
    if (o == null
        || ts >= o.ts + Duration.ofHours(24).toMillis()) {
      order.clear();
      shipped.clear();
      earlyShipTs.clear();
    }
  }
}
```

One simplification remains: when the timer of an early shipment
fires before its order has arrived, the function forgets every early
shipment of that order, including later ones whose own timers are
still pending. That only matters for an order that arrives more than
24 hours after a shipment for it; a production job would expire early
shipments one by one.

Every subtle case (shipment first, shipment just outside the bound,
state cleanup when the order never comes) is hand-written. It is easy
to get wrong and hard to test.

**Flink SQL.** An outer interval join keeps only orders without a
matching shipment:

<!-- book: caption="Flink SQL: orders not shipped within 24 hours" label="lst:flink-sql-sla" -->
```sql
SELECT o.id, o.customer_id, o.ts
FROM orders o
LEFT JOIN shipments s
  ON s.order_id = o.id
 AND s.ts >= o.ts AND s.ts < o.ts + INTERVAL '24' HOUR
WHERE s.order_id IS NULL;
```

Because the join condition bounds `s.ts` relative to `o.ts`, Flink
plans an interval join: it keeps each order until the watermark passes
`o.ts + 24h`, and if nothing matched, emits the order padded with
nulls. The `WHERE` keeps only those rows. The output is insert-only.

**Spark Structured Streaming.** Stream-stream outer joins need
watermarks on both sides and a time-range condition:

<!-- book: caption="Spark Structured Streaming: orders not shipped within 24 hours" label="lst:spark-sla" -->
```python
from pyspark.sql.functions import expr

o = orders.withWatermark("ts", "1 hour").alias("o")
s = shipments.withWatermark("ts", "1 hour").alias("s")

unshipped = (o.join(s,
                    expr("""s.order_id = o.id AND
                            s.ts >= o.ts AND
                            s.ts < o.ts + interval 24 hours"""),
                    "leftOuter")
              .where("s.order_id IS NULL")
              .select("o.*"))
```

The null-padded rows are emitted once the (global) watermark passes
the time bound. (Spark requires the watermark on the right side,
`shipments`, for a left outer join; on the left side it is optional
but bounds the left side's state.) The watermark advances only when
new data arrives, and the global watermark is the minimum over the
inputs, so a quiet `shipments` stream holds back every alert. Spark
does run micro-batches with no new data, but they can only act on a
watermark that has already moved; they do not move it.

**NQL.**

<!-- book: caption="NQL: orders not shipped within 24 hours" label="lst:nql-sla" -->
```nql
orders.{o: it, id, customer_id, ts,
  shipped: shipments[order_id = o.id and ts >= o.ts
                     and ts < o.ts + 24h]}
  [count(shipped) = 0]
  .{id, customer_id, ts}
```

For each order, `shipped` is the list of its shipments within 24 hours.
Inside the filter on `shipments`, the element's fields come first:
`ts` is the shipment's time, and `o.id`, `o.ts` reach the order through
the captured `o`. (Writing `order_id = id` would silently compare the
shipment with its own `id`: the "silent capture" hazard named in the
evolution doc.)

The daily per-warehouse report computes the same nested list per
order:

<!-- book: caption="NQL: on-time shipping per warehouse per day" label="lst:nql-sla-report" -->
```nql
group(orders.{o: it, warehouse, day: tumble(ts, 1d),
    on_time: count(shipments[order_id = o.id and ts >= o.ts
                             and ts < o.ts + 24h]) > 0},
  by: {warehouse, day})
  .{warehouse, day, orders: count(value),
    on_time: count(value[on_time])}
```

**Discussion.**

- *No timers.* The DataStream job's timers are the closing condition
  `wm(shipments) >= o.ts + 24h` of `shipped` (Chapter 11.3). An order's
  membership in the result depends on `count(shipped)`, so it is final
  exactly then, and an append sink fires the alert once
  `wm(shipments)` passes hour 24 — the timer, derived. Like every
  event-time timer, it stalls if `shipments` goes quiet and its
  watermark stops advancing.
- *The nested intermediate is useful.* `shipped` is a real value: the
  report and the alert read the same list; a variant could output the
  late shipments themselves. SQL's outer join flattens matches into
  null-padded rows, which is why the `IS NULL` test is the idiom.
- *Finality combines sources.* A day's report row is final when
  `wm(orders) >= day.end` (no more orders that day) **and**
  `wm(shipments) >= day.end + 24h` (every order's `shipped` is closed).
  Deriving the second conjunct needs the aggregation rule in
  Chapter 11.4 (lifting a per-order condition to the group through the
  bound `o.ts < day.end`) and event-time provenance through the
  projection; in Flink or Spark you would reason it out by hand when
  chaining a window aggregation after the join. The state also differs
  from 15.1's: `on_time` can change for each order until its `shipped`
  closes, so the group's count of on-time orders needs per-order state
  until then (Chapter 12.1).
- *State.* The equality and the time bound turn the filter over the
  lifted `shipments` into an indexed lookup with eviction (Chapter
  12.2). Without the time bound, NQL would report unbounded state, as
  Flink silently keeps a regular join's state forever.

### 15.5 Payments in the reporting currency (temporal join)

**Problem.** A payment processor accepts payments in many currencies.
Finance reports revenue in EUR, converting each payment at the
exchange rate valid when the payment happened. Rates come from a
provider as a stream of updates per currency (several per minute for
major currencies, one per day for exotic ones). Restating last month's
revenue because a rate changed today would be wrong.

**Flink SQL.** An event-time temporal join against a *versioned
table*: a table with a primary key and an event-time attribute, here
an upsert stream of rates.

<!-- book: caption="Flink SQL: event-time temporal join with currency rates" label="lst:flink-sql-temporal" -->
```sql
CREATE TABLE fx_rates (
  currency   STRING,
  rate       DECIMAL(18, 8),
  valid_from TIMESTAMP(3),
  WATERMARK FOR valid_from AS valid_from - INTERVAL '5' SECOND,
  PRIMARY KEY (currency) NOT ENFORCED
) WITH ('connector' = 'upsert-kafka', 'topic' = 'fx-rates'
        /* … */);

SELECT p.id, p.ts, p.amount * r.rate AS amount_eur
FROM payments AS p
JOIN fx_rates FOR SYSTEM_TIME AS OF p.ts AS r
  ON p.currency = r.currency;
```

Flink keeps, per currency, the rate versions a buffered payment might
still need. A payment is emitted when the watermark of
the join operator passes its `ts`. That watermark is the minimum of
the watermarks of both inputs (Chapter 4.3), so once it passes `p.ts`,
no rate version valid at `p.ts` can still arrive. This is where quiet sources hurt. Watermarks are per Kafka partition,
not per currency: if the rates topic's partitions all receive frequent
updates, an exotic currency updated once a day is no problem. But a
partition that receives only rare updates stops advancing its
watermark, and that holds back every payment, unless idleness is
configured. Idleness is not free: once the rates source is marked
idle, the join stops waiting for it, so a payment can be joined with
a stale rate and a newer rate valid at `p.ts` may arrive afterwards.

A *processing-time* temporal join (or a lookup join against a
database) uses whatever rate is current when the payment is processed.
Cheaper, but reprocessing gives different numbers.

**Flink, DataStream API.** Without SQL, the same logic is a keyed
co-process function on `currency`: keep rate versions in a
`MapState<Long, Rate>`, buffer payments until the watermark passes
their `ts` (an event-time timer), look up the latest version not after
`ts`, emit, and delete versions older than the newest one before the
watermark. Alternatively, *broadcast state* (Flink's term; unrelated to NQL's
broadcast) replicates a small rates
table to every instance — but only with "latest rate" semantics.

**Spark Structured Streaming.** Spark has no event-time temporal join.
The common solutions:

<!-- book: caption="Spark Structured Streaming: stream-static join with current rates" label="lst:spark-temporal" -->
```python
from pyspark.sql.functions import col

# Stream-static join: each micro-batch joins with the current
# Delta table.
rates = (spark.read.format("delta")
         .load("/tables/fx_rates_current"))
eur = (payments.join(rates, "currency")
               .select("id", "ts",
                       (col("amount") * col("rate"))
                       .alias("amount_eur")))
```

This is processing-time semantics: the rate current when the
micro-batch runs. For as-of-event-time semantics, people use
`foreachBatch` and do an as-of join in batch against a table of rate
history, with care that each payment's rate version has already
arrived (in practice, by delaying payments by a safety margin), or
write custom stateful logic (`applyInPandasWithState`, or
`transformWithState` in Spark 4).

**NQL.** Both meanings are expressible, and the choice is made by which
table the query names.

If the provider's stream is modelled as an **append-only history** of
rate versions, `fx_history: struct{currency, rate, valid_from} @ (F,)`,
the as-of lookup is a correlated top-1:

<!-- book: caption="NQL: as-of rate lookup in a rate history" label="lst:nql-asof-rate" -->
```nql
payments.{p: it, id, ts,
  rate: sort(
    fx_history[currency = p.currency and valid_from <= p.ts],
    by: desc(valid_from))[0].rate,
  amount_eur: amount * rate}
```

If it is modelled as an **updating table** of current rates,
`fx_current`, keyed by currency, the lookup reads the current rate:

<!-- book: caption="NQL: current rate lookup in a table of rates" label="lst:nql-current-rate" -->
```nql
payments.{p: it, id, ts,
  rate: fx_current[currency = p.currency][0].rate,
  amount_eur: amount * rate}
```

In both queries, `p` is in the output too (a captured `it` is an
ordinary field); a trailing `.{id, ts, rate, amount_eur}` removes it.

**Discussion.**

- *The temporal join is not a new construct.* With rates modelled as
  history, the as-of join is a filter, a sort and an index. The planner
  should recognize the pattern (sort descending by a field bounded
  above by a donor field, take `[0]`) and use an as-of index rather
  than sorting per payment.
- *Finality explains the latency.* The filter bounds `valid_from` by
  `p.ts`, so `rate` is final when `wm(fx_history)` passes `p.ts`
  (strictly, because of `<=`). Flink emits the payment when the
  minimum of both inputs' watermarks passes `p.ts`; NQL's closing
  condition depends only on `wm(fx_history)`, so, on a runtime that
  carries one watermark per source (Chapter 11.6), it can emit earlier
  when `payments` is the slower stream. The quiet-partition problem
  appears as "the closing condition of this payment's list depends on
  `wm(fx_history)`".
- *A payment with no earlier rate.* If no rate version precedes
  `p.ts`, the filtered list is empty and `[0]` is out of range, which
  the evolution doc punts. The query needs a defined answer (null, or
  an error row), as Flink's inner temporal join drops such payments.
- *The second query means what it says.* Under the meaning of a
  query over streams given in Chapter 10.2, `fx_current` inside each payment row is the current
  table, so every rate update changes `amount_eur` for every past
  payment in that currency. As IVM, that is a retraction storm. It is
  the right meaning for "current value of open positions" and the
  wrong one for revenue reporting. NQL does not silently pick one:
  "outer names denote whole values" makes the second query mean
  "current", and the user chooses history to get "as of".
- *Sugar.* If an updating source's history is retained, a
  *hypothetical* `as_of(fx_current, p.ts)` could denote the table as it
  was at `p.ts`, and expand to the first form. Whether a changing
  table may be named without saying which version is meant is open
  decision 3 (Chapter 19).

### 15.6 Account takeover detection (pattern matching)

**Problem.** A bank wants to flag a successful login that follows at
least 3 failed logins for the same user within the preceding 10
minutes, with no successful login in between. Flagged sessions get
step-up authentication.

**Flink SQL.** `MATCH_RECOGNIZE` matches a regular-expression-like
pattern over each partition's rows in event-time order:

<!-- book: caption="Flink SQL: account takeover with `MATCH_RECOGNIZE`" label="lst:flink-sql-match" -->
```sql
SELECT *
FROM logins
MATCH_RECOGNIZE (
  PARTITION BY user_id
  ORDER BY ts
  MEASURES FIRST(F.ts) AS first_fail,
           COUNT(F.ts) AS fails,
           S.ts        AS success_ts
  ONE ROW PER MATCH
  AFTER MATCH SKIP PAST LAST ROW
  PATTERN (F{3,} S) WITHIN INTERVAL '10' MINUTE
  DEFINE F AS F.ok = FALSE,
         S AS S.ok = TRUE
);
```

The pattern says: three or more consecutive failures, then a success,
all within 10 minutes. Flink sorts each user's rows by `ts` as the
watermark advances (buffering rows ahead of the watermark), and runs
an automaton per user.

**Flink, DataStream API** (the CEP library):

<!-- book: caption="Flink DataStream: account takeover with the CEP library" label="lst:flink-cep" -->
```java
Pattern<Login, ?> takeover = Pattern.<Login>begin("fails",
        // like SKIP PAST LAST ROW
        AfterMatchSkipStrategy.skipPastLastEvent())
    .where(new SimpleCondition<Login>() {
        @Override
        public boolean filter(Login l) { return !l.ok; } })
    .timesOrMore(3).consecutive()
    .next("success")
    .where(new SimpleCondition<Login>() {
        @Override
        public boolean filter(Login l) { return l.ok; } })
    .within(Duration.ofMinutes(10));

CEP.pattern(logins.keyBy(l -> l.user), takeover)
   .process(new EmitAlert());
```

The skip strategy matters: Flink's default is to skip nothing, so a
run of five failures followed by a success would produce three
matches (failures 1–5, 2–5 and 3–5), and three alerts for one login.

**Spark Structured Streaming.** Spark has no `MATCH_RECOGNIZE`. The
pattern is written by hand as arbitrary stateful processing per key,
for example with `applyInPandasWithState`:

<!-- book: caption="Spark Structured Streaming: account takeover with `applyInPandasWithState`" label="lst:spark-takeover" -->
```python
from pyspark.sql.streaming.state import GroupStateTimeout

def detect(key, batches, state):
    # recent logins
    buffered = state.get[0] if state.exists else []
    for pdf in batches:
        buffered += pdf[["ts", "ok"]].values.tolist()
    # out-of-order input
    buffered.sort()
    wm = state.getCurrentWatermarkMs()
    # Evaluate only logins at or before the watermark: later ones
    # may still be preceded by out-of-order failures. Emit alerts,
    # keep the last 10 minutes.
    ...
    state.update((kept,))
    state.setTimeoutTimestamp(wm + 10 * 60 * 1000)
    yield alerts_pdf

alerts = (logins.withWatermark("ts", "1 minute")
          .groupBy("user_id")
          .applyInPandasWithState(
              detect, output_schema, state_schema, "append",
              GroupStateTimeout.EventTimeTimeout))
```

Ordering, buffering until the watermark, deciding what to keep, and
not emitting an alert twice are all the user's job.

**NQL.**

<!-- book: caption="NQL: account takeover detection" label="lst:nql-takeover" -->
```nql
flatten(group(logins, by: {user}).(
  value[ok].{s: it, user, at: ts,
    floor: max(value[ok and ts < s.ts and ts >= s.ts - 10m].ts)
           ?? s.ts - 10m,
    fails: count(value[not ok and ts >= floor and ts < s.ts])}
  [fails >= 3]
  .{user, at, fails}))
```

For each user, for each successful login `s`: `floor` is the latest
earlier success within 10 minutes, or 10 minutes before `s` if there is
none; `fails` counts failures between `floor` and `s`. (A failure
with exactly the same timestamp as the earlier success is counted;
the business rule has to say whether that is right.) Inside
`value[ok].{ … }`, `value` is still the user's whole list of logins (a
login has no `value` field, so the name resolves to the enclosing group
row's field), `user` resolves to the group row's key for the same
reason, and `floor` resolves to the sibling item. The last step,
`.{user, at, fails}`, keeps only the fields the alert needs: `s` and
`floor` are ordinary fields and would otherwise be in the output.

The query flattens for the same reason as the sessions of 15.3. Each
user's list of alerts never closes (more logins can always come), so
a row per user would never be final. An append sink needs one row per
alert, and each of those becomes final on its own.

**Discussion.**

- *Expressible, with care.* The query is a precise statement of the
  business rule, and the reference executor can check a Flink or Spark
  implementation against it on recorded data. But it is not easy to
  read, and longer patterns (sequences of different event kinds,
  optional steps) quickly become unreadable as self-comparisons.
- *Finality.* Every filter inside an alert is bounded above by `s.ts`
  with a strict `<`, so an alert's fields, and its membership in the
  output, are final when `wm(logins) >= s.ts`. That is the "buffer
  until the watermark" logic of the Spark code, derived.
- *State is bounded, but the planner must see it.* All filters are
  bounded below by `s.ts - 10m`, so only the last 10 minutes of a
  user's logins are ever needed. A planner that derives lower bounds
  from predicates (as it derives upper bounds for closing conditions)
  can keep a 10-minute buffer per user. Executed naively, the query is
  quadratic per user.
- *A dedicated function is probably right.* Like SQL, NQL would likely
  want a whole-list pattern function, *hypothetically*
  `match(sort(value, by: ts), pattern: …)`, returning the list of
  matches. NQL's advantage is that its result, a list of matches each
  with its list of matched rows, is a natural nested value rather than
  `MEASURES` flattened into columns.

### 15.7 Customer 360 documents from database changes (CDC, IVM)

**Problem.** A retailer's support tool and site search need one
document per customer: profile, orders with their items and totals,
and lifetime value. The source of truth is a Postgres database with
`customers`, `orders` and `order_items`. Debezium publishes every row
change to Kafka. The documents live in Elasticsearch and must reflect
a change within seconds.

This is not windowed stream processing: there is no event time, no
window, and nothing ever becomes final. It is IVM: maintain a view
over three changing tables. It is also one of the most common Flink
use cases in practice.

**Flink SQL.** Each CDC topic is a dynamic table whose changelog has
inserts, updates and deletes. The document is built bottom-up with
joins and aggregations:

<!-- book: caption="Flink SQL: customer documents from CDC topics" label="lst:flink-sql-c360" -->
```sql
CREATE TABLE customers (
  id BIGINT, name STRING, email STRING,
  PRIMARY KEY (id) NOT ENFORCED
) WITH ('connector' = 'kafka',
        'format' = 'debezium-json' /* … */);
CREATE TABLE orders (
  id BIGINT, customer_id BIGINT, status STRING, ts TIMESTAMP(3),
  PRIMARY KEY (id) NOT ENFORCED
) WITH (/* … */);
CREATE TABLE order_items (
  order_id BIGINT, sku STRING, qty INT, price DECIMAL(10, 2),
  PRIMARY KEY (order_id, sku) NOT ENFORCED
) WITH (/* … */);

CREATE VIEW order_docs AS
SELECT o.id, o.customer_id, o.status, o.ts,
       JSON_ARRAYAGG(JSON_OBJECT('sku' VALUE i.sku,
                                 'qty' VALUE i.qty,
                                 'price' VALUE i.price)) AS items,
       SUM(i.qty * i.price) AS total
FROM orders o LEFT JOIN order_items i ON i.order_id = o.id
GROUP BY o.id, o.customer_id, o.status, o.ts;

-- Elasticsearch sink, upsert by id
INSERT INTO customer_docs
SELECT c.id, c.name, c.email,
       JSON_ARRAYAGG(JSON_OBJECT('id' VALUE d.id,
                                 'status' VALUE d.status,
                                 'items' VALUE d.items,
                                 'total' VALUE d.total))
         AS orders,
       SUM(d.total) AS lifetime_value
FROM customers c LEFT JOIN order_docs d ON d.customer_id = c.id
GROUP BY c.id, c.name, c.email;
```

It works, with costs that are worth spelling out:

- *Re-nesting through strings or arrays.* The nested document is
  rebuilt by aggregation. How nested JSON values and arrays of rows
  embed, and which aggregate functions support retraction, depend on
  the Flink version; check before relying on it. Array order is not
  guaranteed.
- *State duplication.* Each regular join keeps both of its inputs in
  state, and each aggregation keeps what it needs to handle
  retractions. Orders are stored in the first join, the first
  aggregation and the second join.
- *Update amplification.* A change to one item retracts and reinserts
  the order's joined rows, recomputes the order's `items` array,
  retracts and reinserts the order's row in the second join, and
  recomputes the customer's `orders` array. A change to a customer's
  name retracts and reinserts every joined row of that customer.

**Flink, DataStream API.** Hand-written, this needs two keyed stages:
items are keyed by `order_id` and joined with orders to learn their
`customer_id`; then everything is keyed by `customer_id`, where a
process function keeps the customer's profile, orders and items in
`MapState` and emits the rebuilt document on every change. Efficient,
but it is a custom application.

**Spark Structured Streaming.** Spark's streaming joins and
aggregations do not consume updates and deletes, so CDC is usually
applied to tables first (Delta Lake `MERGE INTO` in `foreachBatch`, or
a platform feature such as Databricks' change-application pipelines).
The documents are then rebuilt for the customers a micro-batch
touched:

<!-- book: caption="Spark Structured Streaming: rebuilding customer documents per micro-batch" label="lst:spark-c360" -->
```python
def rebuild_docs(changes_df, batch_id):
    # MERGE each table's changes
    apply_changes_to_delta(changes_df)
    # items -> orders -> customers
    touched = affected_customer_ids(changes_df)
    docs = (
        spark.table("customers")
        .join(touched, "id")
        # batch query, collect_list(struct(...))
        .join(orders_with_items, ..., "left")
        .groupBy("id", "name", "email")
        .agg(
            collect_list(
                struct("order_id", "status", "items", "total")
            ).alias("orders"),
            sum("total").alias("lifetime_value"),
        )
    )
    # upsert by id
    write_to_elasticsearch(docs, batch_id)
```

`affected_customer_ids` must follow the foreign keys by hand, including
for deletes, where the deleted row's `customer_id` must come from the
change event's "before" image.

**NQL.**

<!-- book: caption="NQL: the customer 360 document" label="lst:nql-c360" -->
```nql
customers.{c: it, id, name, email,
  orders: orders[customer_id = c.id].{o: it, id, status, ts,
    items: order_items[order_id = o.id].{sku, qty, price},
    total: sum(items.(qty * price))}
    .{id, status, ts, items, total},
  lifetime_value: sum(orders.total)}
.{id, name, email, orders, lifetime_value}
```

Inside the customer projection, `orders` in `sum(orders.total)` is the
sibling item just defined (this customer's orders), which shadows the
catalog table of the same name; `items` in `total` is likewise the
sibling defined just before it. The two
trailing projections drop `c` and `o`: they are ordinary fields, and
until NQL has hidden fields (punted in the evolution doc) a captured
`it` stays in the output unless it is projected away.

**Discussion.**

- *The query is the document.* The output type is the Elasticsearch
  mapping. There is no re-nesting step and no array-order question for
  the nesting itself.
- *IVM, not windows.* All three sources are updating, so nothing is
  final, and the sink is an upsert sink keyed by customer `id`. The
  planner checks that the output has a key (Chapter 13.1): customer
  `id` from the primary key.
- *Changes are path-addressed.* An item update becomes changes at
  `customers⟨7⟩.orders⟨42⟩.items⟨"SKU-1"⟩`, `customers⟨7⟩.orders⟨42⟩.total`
  and `customers⟨7⟩.lifetime_value` (Chapter 13.2). A sink that
  supports partial updates applies those; otherwise the sink receives
  the whole of `customers⟨7⟩`.
- *Less duplicated state, in principle.* The two correlated filters
  become indexes: orders by `customer_id`, items by `order_id`. With
  the shredded representation of Chapter 17, each base table is
  stored once, keyed by its key path, plus the accumulators for
  `total` and `lifetime_value` (and, for a sink that only takes whole
  documents, what is needed to rebuild one). Flink's plan stores the
  same rows several times because its joins and aggregations are
  separate operators that each own their state. The price of keying
  by path is re-parenting: an order that moves to another customer
  moves its items too (Chapter 13.1).
- *Bounded lists are the expensive part.* "The 10 most recent orders"
  (`sort(…, by: desc(ts))[:10]`) is cheap to maintain when orders are
  only inserted, but a delete or a change to `ts` may need the 11th
  order, so all of the customer's orders must be kept.

### 15.8 Summary

<!-- book: caption="The seven workloads in Flink, Spark and NQL" label="tbl:workload-summary" widths="0.2 0.25 0.22 0.33" -->
| Workload | Flink | Spark | NQL |
| --- | --- | --- | --- |
| Tumbling aggregation | Window TVF or `window().aggregate()` | `groupBy(window())`, append mode | `group` by `tumble(ts)`; final and state inferred |
| Window top-N | `ROW_NUMBER()` pattern, flat output | `foreachBatch` workaround | `group` in `group`, `sort`, `[:n]`; nested output |
| Sessions | Session windows with merging accumulators | `session_window` | `sessions` whole-list function; ordered path is an expression |
| SLA timeout | Outer interval join, or timers | Outer stream-stream join | nested filter + `count(…) = 0`; timer is the closing condition |
| As-of enrichment | Temporal join on a versioned table | No native support | top-1 over history; "current" vs "as of" chosen by the table named |
| Pattern detection | `MATCH_RECOGNIZE`, CEP library | Custom stateful code | expressible by self-comparison; wants a `match` function |
| CDC documents | Joins + array aggregation, duplicated state | `MERGE` + rebuild in `foreachBatch` | The query is the document; path-addressed changes |

NQL is strongest where results nest (top-N, sessions with contents,
documents, joins with timeouts) and where Flink needs hand-written
process functions. It is weakest where the business logic is not a
query: calling external services, machine learning inference, custom
side effects. Those need a user-defined function story (Chapter 18).

---

# Part IV — Incremental view maintenance and open questions

## 16. Incremental view maintenance from scratch

### 16.1 The idea

A *view* is a query whose result is kept, not recomputed on every
read. When its inputs change, the stored result must change too.
*Incremental* view maintenance computes the change to the result from
the change to the inputs, instead of recomputing the whole result:

<!-- book: caption="Incremental view maintenance: the delta query" label="lst:ivm-delta-query" -->
```text
Q(old input + Δinput) = Q(old input) + ΔQ(old input, Δinput)
```

where `ΔQ` is the *delta query*: an expression that is cheap when
`Δinput` is small. Deriving `ΔQ` from `Q` is the whole problem.

### 16.2 Changes as weighted multisets (Z-sets)

The cleanest representation of a change, used by DBSP (the theory
behind Feldera) and Differential Dataflow (behind Materialize), is a
**Z-set**: a map from rows to integer *weights*. A table is a Z-set
whose weights are positive (a row's multiplicity). A change is a
Z-set whose weights can be negative:

<!-- book: caption="A table, a change and the new table as Z-sets" label="lst:zset-example" -->
```text
table      {Ann: 1, Bob: 1}
change     {Bob: -1, Bea: +1}        (delete Bob, insert Bea)
new table  {Ann: 1, Bea: 1}          = table + change
```

An update is a deletion plus an insertion. Flink's `-U`/`+U` are
exactly weight `-1` and `+1`. With Z-sets, "apply a change" is
addition, and the algebra of deltas becomes the algebra of addition.

### 16.3 Linear operators

An operator `f` is **linear** if `f(a + b) = f(a) + f(b)`. Then
`Δf = f(Δinput)`: run the operator on the change alone. Filter,
projection (map) and union are linear over Z-sets:

<!-- book: caption="Linearity of a filter over Z-sets" label="lst:filter-linear" -->
```text
filter_p(table + change) = filter_p(table) + filter_p(change)
```

So filters and projections need no state: each change flows through
on its own. Grouping a row under its key is also linear (it is a map
from row to `(key, row)`).

Aggregates such as `sum` and `count` are linear *per group*: the sum
of a group after a change is the old sum plus the sum of the change's
weighted values. They need one accumulator per group, and they handle
deletions naturally (negative weights subtract).

### 16.4 Bilinear operators: joins

A join is **bilinear**: linear in each input separately. Expanding
`(A + ΔA) ⋈ (B + ΔB)`:

<!-- book: caption="The delta of a join" label="lst:join-delta" -->
```text
Δ(A ⋈ B) = ΔA ⋈ B  +  A ⋈ ΔB  +  ΔA ⋈ ΔB
```

To compute `ΔA ⋈ B`, the operator needs `B` — so a join must store
both of its inputs (or indexes of them), keyed by the join key. That
is the state of a streaming regular join (Chapter 7.1), derived.

### 16.5 Non-linear operators

Some operators are not linear:

- `distinct` (set semantics): a row's weight in the output is 1 if its
  input weight is positive. Maintaining it needs the input weights.
- `min` and `max`: deleting the current maximum requires knowing the
  next one, so the operator keeps a sorted multiset per group.
- Top-N, ranking, sorting: similar, with an ordered index per group.
- Negation, `NOT EXISTS`, outer joins: expressible via the others, at
  the cost of their state.

The general recipe for a non-linear operator is to keep enough of its
input, indexed, to recompute its output for the affected groups only.

### 16.6 DBSP in one page

DBSP (Budiu, Chajed, McSherry, Ryzhyk, Tannen; VLDB 2023) gives a compact
theory of all this. A *stream* is a sequence of values indexed by
logical time `0, 1, 2, …`. Two operators on streams:

- **I** (integrate): running sum. `I(s)[t] = s[0] + … + s[t]`.
  Turns a stream of changes into a stream of snapshots.
- **D** (differentiate): `D(s)[t] = s[t] - s[t-1]`. Turns snapshots
  into changes.

A query `Q` on snapshots lifts to streams pointwise (`Q↑`, apply `Q`
at every time). (This is DBSP's lifting, not NQL's `LiftNode`, and
"stream" here means a sequence indexed by logical time, not an
unbounded input.) Its incremental version is:

<!-- book: caption="The incremental form of a query in DBSP" label="lst:dbsp-incremental" -->
```text
Q^Δ = D ∘ Q↑ ∘ I
```

"integrate the changes, apply the query, differentiate the result",
which is correct by definition and then *optimized* using algebraic
rules:

- **Chain rule**: `(Q₁ ∘ Q₂)^Δ = Q₁^Δ ∘ Q₂^Δ`. A query's incremental
  form is built operator by operator.
- **Linear operators**: `Q^Δ = Q`. No state.
- **Bilinear operators**: the join expansion of 16.4, with `I` on each
  side being the stored input.

Recursive queries are fixed points, and DBSP handles them with
*nested* streams (a stream of streams: the outer index is input time,
the inner one is the iteration). Differential Dataflow handles them
with partially ordered timestamps `(input time, iteration)`.

### 16.7 Time, consistency and frontiers

An IVM system processes changes tagged with a logical time (a
database transaction id, a Kafka offset batch). Its output at time `t`
is consistent: the result of the query over the inputs as of `t`, not
a mix of `t` and `t+1`. Differential Dataflow tracks a **frontier**
per operator: the lower bound of the times at which changes may still
arrive (formally an *antichain*, because timestamps are only partially
ordered).
Once the frontier passes `t`, the operator's output at `t` is
complete. A frontier is the generalization of a watermark: a watermark
is a frontier over event time.

### 16.8 IVM and stream processing, again

IVM keeps every result correct; it does not, by itself, ever let go of
anything. Stream processing adds event time, and with it the facts
that let a system emit final results and evict state (Chapter 9.4).
Systems like RisingWave (with watermarks) and Materialize (with
*temporal filters*, predicates comparing a row's time with the current
logical time, `mz_now()`, so rows leave the result as time passes) are
IVM engines that add such facts for exactly this reason; Flink
SQL is a stream processor whose dynamic-table semantics is IVM.

## 17. IVM for NQL

This chapter sketches how the NQL LQP could be maintained
incrementally. The central problem is nesting: Z-sets and the delta
rules of Chapter 16 are for flat relations, while an NQL value is a
list of rows whose fields may themselves be lists.

### 17.1 Two approaches to nested IVM

1. **Nested Z-sets.** Let a row's field value itself be a Z-set, and
   define deltas recursively: a change to an outer row's nested list
   is a Z-set nested inside a change of the outer row. Koch, Lupei and
   Tannen (PODS 2016, *Incremental View Maintenance for Collection
   Programming*) give delta rules for nested collections in this
   style. It is the most direct, but the state is nested objects,
   which are expensive to update in place and awkward to partition
   across machines.
2. **Shredding.** Represent a nested value as a set of flat relations,
   one per level of nesting, each row carrying the keys of the rows it
   is nested in (its full key path, Chapter 13.1). Maintain the flat relations with ordinary IVM, and
   re-nest only at the sink. This is the technique of *query
   shredding* (Cheney, Lindley and Wadler, SIGMOD 2014) for evaluating
   nested queries on flat engines. It is the usual choice for
   distributed engines.

The proposal here is shredding, because NQL's cardinality model
already describes the shredded schema.

### 17.2 The cardinality stack is the shredding schema

A value of type `T @ (A₁, …, Aₙ)` is, in shredded form, a flat keyed
relation whose rows are identified by key paths `(k₁, …, kₙ)`, one key
per axis (Chapter 13.1). A `struct` field that is itself a list on
axis `B` is another relation keyed by `(k₁, …, kₙ, k_B)`. For the
Customer 360 document (Chapter 15.7):

<!-- book: figure="figures/shredding.tikz" caption="The Customer 360 type and its shredded relations, one per level" label="fig:shredding" -->
```text
nested type
  struct{id, name, email,
         orders: struct{id, status, ts,
                        items: struct{sku, qty, price} @ (I,),
                        total} @ (O,),
         lifetime_value} @ (C,)

shredded relations
  C      : (c)        → {id, name, email, lifetime_value}
  C.O    : (c, o)     → {id, status, ts, total}
  C.O.I  : (c, o, i)  → {sku, qty, price}
```

Each LQP node's value is one or more such relations, and every
construct of the cardinality model has a flat counterpart:

<!-- book: caption="Flat counterparts of NQL constructs over key paths" label="tbl:shredding-constructs" widths="0.3 0.7" -->
| NQL construct | Flat counterpart over key paths |
| --- | --- |
| Value at cardinality `(A₁ … Aₙ)` | relation keyed by `(k₁ … kₙ)` |
| Pointwise `BinaryExprNode` (both operands at the same cardinality) | a join of the two operands' relations on the full key path. If the operands are separate LQP nodes, they are separate relations and the join is bilinear and keeps state; fusing operands of the same row into one relation (one map) avoids that |
| `FieldAccessNode` of a scalar field | a map; linear |
| `FieldAccessNode` of a nested list field | the nested relation keyed by `(k₁ … kₙ, k_B)` |
| `LiftNode` with `zip_depth = d` | a join of the donor's keys with the producer on the first `d` key components; the producer is broadcast over the rest (see 17.3 for the three cases of `d`) |
| Filter `xs[p]` | a filter on the relation of the last axis, linear when `p` reads only the row itself; when `p` reads other lists (`count(shipped) = 0`, `ts >= floor`) it is a join with them. The rows nested under the kept rows follow by a semijoin on the key, which keeps state |
| Projection | a map per row (linear), producing the output relations; when its fields come from several LQP nodes, assembling them is a join of their relations on the key path, as for `BinaryExprNode` |
| `group(xs, by: k)` | rekey: row with key path `(…, r)` becomes `(…, k(row), r)`; linear. The list of groups is the `distinct` of `k` values with positive weight; non-linear |
| Reducers (`count`, `sum`, …) | aggregation over the last axes, grouped by the key path of `K`; linear per group for `count` and `sum`, non-linear for `min`, `max` |
| `sort`, `[i]`, slices | an ordered index per parent key path; non-linear |
| `recurse` (not yet designed) | a fixed point: DBSP nested streams or Differential iteration |

### 17.3 Lifts, again

The `LiftNode` row of the table is where the cost of nesting lives,
and where the "outer names denote whole values" rule meets IVM:

- **`zip_depth = len(K)`** (an operand at exactly `K` lifted to a
  longer donor, such as an order's value at `(O,)` lifted to each item
  at `(O, I)`): a one-to-many join on a key prefix. A change to the
  producer touches every donor row under that prefix (every item of
  the order), which is proportional to the data it really affects.
- **`0 < zip_depth < len(K)`** (a name resolved in an enclosing frame
  between the outermost and the innermost, as in the returns example of
  `docs/cardinality.md`): a join on the first `zip_depth` key
  components, broadcast over the rest. A producer change touches every
  donor row under its prefix.
- **`zip_depth = 0`** (a whole table broadcast into every row of `K`,
  such as `shipments` inside `orders.{…}`): a cross product of the
  donor's keys with the producer. Bilinear: by 16.4,
  `Δ(lift) = Δdonor × producer + donor × Δproducer + Δdonor × Δproducer`.
  A single new shipment changes the lifted list in **every** order
  row. That is the correct meaning, and it is why the filter over the
  lift must be rewritten into an indexed join (Chapter 12.2): after
  the rewrite, `donor × Δproducer` probes an index of orders by `id`
  with the new shipment's `order_id` and touches one order.

So decorrelation is not just an optimization for IVM in NQL: it turns
an operator whose delta touches every row into one whose delta touches
the matching rows.

### 17.4 A worked delta: one order item changes

In Customer 360, the quantity of item `SKU-1` in order 42 of customer 7
changes from 1 to 2. The base change is:

<!-- book: caption="Base change: the quantity of one order item changes" label="lst:delta-base" -->
```text
Δorder_items = { (42, SKU-1, qty 1, 10.0): -1,
                 (42, SKU-1, qty 2, 10.0): +1 }
```

1. **The filter over the lifted `order_items`** (`order_items[order_id = o.id]`)
   was rewritten into an indexed join. The changed item's
   `order_id` (42) probes the index of the donor rows, orders by `id`,
   and finds order 42 at key path `(7, 42)`. The delta at
   `C.O.I` is:
   `{(7, 42, SKU-1) → qty 1: -1, (7, 42, SKU-1) → qty 2: +1}`.
2. **Projection `.{sku, qty, price}`** is linear: the delta passes
   through, mapped.
3. **`total: sum(items.(qty * price))`** is linear per group `(7, 42)`:
   the accumulator adds `-10.0 + 20.0`. The delta at `C.O` is
   `total: T → T + 10.0` for `(7, 42)`.
4. **`lifetime_value: sum(orders.total)`**: the accumulator for
   `(7)` receives the change of `total` from step 3, `-T + (T + 10.0)`.
   The delta at `C` is `lifetime_value: L → L + 10.0` for `(7)`.
5. **The sink** receives three path-addressed changes (Chapter 13.2):

<!-- book: caption="Path-addressed changes emitted to the sink" label="lst:delta-sink" -->
```text
-U/+U customers⟨7⟩.orders⟨42⟩.items⟨"SKU-1"⟩.qty     1 → 2
-U/+U customers⟨7⟩.orders⟨42⟩.total                  T → T + 10.0
-U/+U customers⟨7⟩.lifetime_value                    L → L + 10.0
```

State touched: one index probe, the stored `C.O.I` row for
`(7, 42, SKU-1)`, and two accumulators. If `total` is computed by a
different LQP node from the order's other fields, attaching it to the
order row is one more keyed join (17.2), unless the planner fuses the
two. Compare the Flink
SQL plan of 15.7, where the same change retracts and re-emits a joined
row, recomputes the order's `items` array, and retracts and re-emits
the order in the second join and the customer's `orders` array.

### 17.5 What a runtime for this looks like

There are two realistic paths, and neither involves building a
streaming runtime from scratch:

- **Compile the shredded plan to an existing IVM engine.** DBSP
  (Feldera) and Differential Dataflow take a dataflow of linear,
  bilinear and non-linear operators over keyed relations and
  incrementalize it, including recursion. The NQL planner's job is
  shredding, decorrelation, deriving keys, closing conditions and
  state shapes, and re-nesting at the sink.
- **Compile to Flink's runtime operators.** Flink brings checkpoints,
  savepoints, connectors and operations at scale. Its SQL planner is
  flat and would be bypassed: NQL would generate a job graph of
  Flink's join, aggregation and process operators directly. The
  re-nesting and path-addressed changes would be NQL's own operators.

Either way, the existing Python executor stays the reference
(Chapter 10.2).

### 17.6 Consistency of nested output

A nested value is updated through several shredded relations. A sink
must not see a half-applied change — the item updated but not the
order's `total`. The changes of one input transaction must reach the
sink together. IVM engines do this by tagging changes with logical
times and emitting a time's changes only once its frontier has passed
(Chapter 16.7). The re-nesting step at the sink groups a time's
changes by the top-level key, so each document receives one atomic
update per input transaction.

## 18. Issues

**1. Whole values against time.** "Outer names denote whole values"
is clean in batch. Over changing tables, the whole value of
`fx_current` is the *current* one, which makes every past row depend
on today's data (15.5). Either the language requires a choice
(history or `as_of`) wherever an updating table is read inside rows
of a stream, or the planner warns about it. This is the question
where NQL's existing rules meet time most directly.

**2. The planner is not optional.** In batch, a naive plan is slow. In
streaming and IVM, a naive plan has unbounded state (lifts with
`zip_depth` 0) or deltas that touch every row (17.3). Fusing reducers
into `group`, decorrelating filters over lifts, and deriving bounds
from predicates all have to exist before anything runs at scale.

**3. Rows need keys.** NQL's lists are multisets without identity.
Keys per axis (13.1) must be derived through every operator, and
errors given where a key is needed and none can be derived.

**4. Late data and the denotation.** The denotation of 10.2 is over
"the tables the streams have filled". If late rows are dropped, the
table is "rows that arrived before the watermark passed them", which
depends on arrival timing and is therefore not deterministic. Options:

- late rows update results for as long as they arrive (unbounded
  allowed lateness): the denotation is kept, "final" becomes "final
  unless the watermark was wrong", but state can never be evicted;
- late rows update results within a bounded allowed lateness and are
  dropped after it: the common practical choice, which has the
  problems of the next option for rows later than the bound,
- late rows are dropped and counted (the denotation is over the rows
  kept; reprocessing may differ),
- late rows go to a separate source of their own (a side output), so
  a query can read them explicitly.

**5. Retraction amplification.** One late row in an event-time
`sort` followed by a running total (`prefix`, not yet designed)
changes every later row. One change deep in a big document rewrites
the document for whole-document sinks. Neither is specific to NQL, but
nesting makes large values more common.

**6. Ordering.** Lists versus bags is punted in the evolution doc. A
stream has an arrival order that must not leak into the meaning:
`value[0]` on an unordered list is non-deterministic, so a
deduplication must be written `sort(value, by: …)[0]`. The type system
could reject indexing an unordered list.

**7. Windows and patterns need designing.** `tumble`, `hop`,
`sessions`, `match` and `as_of` are hypothetical here. `tumble` and
`hop` are window-assignment functions; `sessions` is a whole-list
function. The evolution doc anticipates whole-list functions used
through the pipe; stream windows would be a new use of them, distinct
from SQL-style `OVER` window functions, and streaming makes that
design concrete.

**8. Processing time.** Kept out of queries (10.2). Some workloads
need it (timeouts relative to the wall clock, "now" in alerts). A
source field stamped on arrival, with the query treating it like any
other field, keeps the query deterministic over its input.

**9. Logic that is not a query.** Calling an external service per
event (asynchronous I/O), model inference, sending emails with
exactly-once semantics, custom timers. Flink's DataStream API covers
these; NQL would need user-defined functions with declared properties
(deterministic or not, cost, whether they can be retried).

**10. Physical properties.** Parallelism, partitioning by key,
watermark alignment between fast and slow sources, idleness, state
backend tuning. These are runtime configuration, not language, but a
planner that derives keys and state shapes can choose partitioning
keys automatically.

## 19. Open decisions

These are questions for the owner. Each lists the options and a
recommendation.

1. **Denotation.** Does a query over streams mean the value of the
   query over the tables the streams have filled (Chapter 10.2), with
   finality as a derived property? Or does streaming get its own
   semantics, such as "a stream of final results"?
   *Recommendation:* one denotation; it makes the existing executor the
   oracle for every streaming runtime.
2. **Where finality lives.** Are closing conditions derived at
   compile time and attached to the LQP node that mints each alignment
   (Chapter 11.3), so that "this output can go to an append sink" is
   checked before the job runs? Or is finality a runtime property only?
   *Recommendation:* compile time, on the minting node, next to the
   identity key.
3. **Changing tables inside rows.** When an updating table is named
   inside a row of a stream, does it mean the current table (the
   literal reading of "outer names denote whole values"), must the
   query say `as_of(…)`, or must the source be modelled as history?
   *Recommendation:* keep the literal meaning, add `as_of`, and warn
   when an updating table is read inside rows of a stream without it.
4. **Late data.** Is late-data handling a source fact invisible to
   queries (update, or drop and count), or can a query read late rows
   as their own source?
   *Recommendation:* a source fact, with late rows available as a
   separate source for queries that want them.
5. **Keys.** Are identity keys per axis derived (primary keys,
   `group` keys, source offsets) by the node that mints each
   alignment?
   *Recommendation:* yes; needed for any update-mode sink and for IVM.
6. **Nested IVM representation.** Shredding (Chapter 17.1) or nested
   Z-sets?
   *Recommendation:* shredding, since cardinality already describes it.
7. **Runtime target.** Compile to an IVM engine (DBSP, Differential
   Dataflow), to Flink's runtime operators, or build an NQL runtime?
   *Recommendation:* a spike that compiles two workloads (15.1 and
   15.7) to DBSP, and compares its output with the reference executor.
8. **Windows and patterns.** Which of `tumble`, `hop`, `sessions`,
   `match` are library functions, and do they need anything from the
   language beyond whole-list functions (Chapter 15)?
   *Recommendation:* all four are library functions. `tumble` and
   `hop` are scalar functions of a timestamp and can be added now.
   `sessions` and `match` are whole-list functions that take per-row
   arguments, so decide their signatures together with the lambda
   design. Beyond that, the language needs only duration literals.

<!-- book: backmatter -->
## Glossary

<!-- book: nocaption widths="0.3 0.7" -->
| Term | Meaning |
| --- | --- |
| Allowed lateness | How long a window's state is kept after it fires, so late rows can update it |
| Append (output mode) | Emit only final rows, each once |
| Backpressure | A slow operator making its upstream operators wait, through full buffers |
| Barrier | A marker injected into streams to delimit a checkpoint (Flink) |
| Bounded out-of-orderness | A watermark strategy: watermark = largest event time seen minus a fixed allowance |
| CDC | Change data capture: publishing a database's row changes as a stream |
| Changelog | A stream of row changes: `+I`, `-U`, `+U`, `-D` |
| Checkpoint | A consistent snapshot of all operator state plus input positions |
| Closed (NQL, proposed) | A list whose membership is final |
| Closing condition (NQL, proposed) | An expression, derived for the node that mints an alignment, over final fields of the row each new list belongs to and the sources' watermarks; when true, that list is closed |
| Dynamic table | A table that changes over time; Flink SQL's model of a stream |
| Event time | When the event happened, a field of the row |
| Event-time provenance (NQL, proposed) | Which source's event time a field is, or bounds, traced through the query |
| Exactly-once | Every input row affects state (and, with suitable sinks, output) exactly once, even across failures |
| Final (NQL, proposed) | A part of the query's value that is the same in every input consistent with the watermarks |
| Frontier | The lower bound of the logical times at which changes may still arrive; generalizes a watermark |
| Hopping window | Fixed-size windows that overlap by a slide smaller than the size |
| Identity key (NQL, proposed) | The key naming one row of one axis's list, so a change can say which row it changes |
| Idleness | Excluding a source partition with no recent data from the watermark minimum |
| Ingestion time | When the event entered the messaging system |
| Interval join | A stream join with a time bound between the two sides, so both can be evicted |
| IVM | Incremental view maintenance: computing a result's changes from its inputs' changes |
| Keyed state | State partitioned by a key, so each parallel instance holds its keys' state |
| Late row | A row whose event time is before the watermark when it arrives |
| Micro-batch | One step of Spark's streaming execution: a small batch query over newly arrived input |
| Processing time | When the processor sees the row (wall clock) |
| Retraction | A change that withdraws an earlier emitted row (`-U`, `-D`) |
| Savepoint | A deliberately taken, portable checkpoint used to restart a changed job |
| Session window | A per-key burst of activity ended by a gap of inactivity |
| Shredding | Representing a nested value as flat relations, one per level, each row keyed by its key path |
| Side output | A separate output stream, often for late rows |
| State | What an operator remembers between rows |
| Trigger | The rule deciding when a window emits a result |
| Temporal join | Enriching each row with a versioned table's row as of the row's time |
| Timer | A per-key callback at an event time or processing time |
| Tumbling window | Fixed-size, non-overlapping windows covering the time line |
| Update (output mode) | Emit changed rows, identified by key |
| Upsert | A change identified by key that replaces the row with that key |
| Watermark | A declaration that no more rows with earlier event time are expected |
| Z-set | A map from rows to integer weights; tables and changes in DBSP |
