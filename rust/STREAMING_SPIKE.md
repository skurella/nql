# Streaming spike

The report of the streaming spike: what runs, the answers to the questions it was given, the numbered
decisions for the owner to confirm, and what was found. The design is [STREAMING_PLAN.md](STREAMING_PLAN.md),
the engine [STREAMING_ENGINE.md](STREAMING_ENGINE.md), and the prior art, reviews and measurements are in
[streaming-research/](streaming-research/).

## In short

- **Any query can be kept current, and the language did not change for it.** The result is always what the query gives on the
  input so far. A window is a `group` key, a stream join is a filter or a link. What is late, what is final and where
  state lives are configuration.
- **A change is a tree with the shape of the value.** Every element of a list has an id at run time (a primary
  key, an offset in a file, a group's key), so one quantity deep in a customer's document is one short path.
- **The plan is the same LQP, with a second evaluator.** After rewrites that single runs gain from too. A rule that is missing
  costs time, never correctness: the node is computed again for the row that was touched.
- **Changes travel** as numbered lines of JSON, by file, pipe or Kafka topic. Another process applies them and holds the
  same value.
- **A view goes on after `kill -9`** with nothing lost and nothing twice, over files, Postgres and Kafka.
- **It is a spike.** [What I would change before building it for real](#before-building-this-for-real) is the part to argue about.

## A tour

A log that grows. Rows that only come are printed as they come; a result that changes redraws on a terminal:

```sh
nq --follow 'it[level::text = "error"].{ts, msg}' app.ndjson
nq --follow 'group(it.{level: level::text}, by: {level}).{level, n: count(value)}' app.ndjson
```

A database, by logical replication; the changes go to a second process, which queries the value they make:

```sh
nq --follow 'customers.{id, name, spent: sum(orders.total)}' postgres://localhost/shop -t changes \
  | ssh other nq --follow 'it[spent > 500]' changes:-
```

What it will cost, asked before it runs:

```console
$ nq explain --follow 'sort(it, by: desc(ts::int))[:10].msg' app.ndjson
gives    rows that come, change and go
keeps    bounded: 10 entries  the slice, for [:10]
follows  it as rows are appended; no rows are kept
```

Views, in `nq.yaml`, kept by `nq run`. This is the demo (`examples/streaming/live`), over a Postgres and a Kafka topic at once:

```yaml
sources:
  shop: {package: postgres, location: "postgres://localhost/shop", slot: nq_live}
  clicks:
    location: kafka://localhost:9092/clicks
    type: "struct(id: int, user: int, page: text, at: timestamp)"
    event_time: at        # when a row happened
    lateness: 1m          # how far behind the newest it may be
    unique: id            # a record sent twice counts once
links:
  shop.customers.clicks: {to: clicks, on: {id: user}}
queries:
  live: |
    shop.customers.{id, name,
      spent: sum(orders.total),
      orders: orders.{id, total, status},
      visits: count(clicks),
      last_pages: sort(clicks, by: desc(at))[:3].page}
views:
  live: {to: {location: "kafka://localhost:9092/live", format: changes}}
state: .nq/state
```

A second `nq run` reads that topic and keeps a SQLite table and a file of alerts. Both are killed at random moments while a writer
goes on; at the end both hold what a single run gives.

Windows, and rows given once. `final` needs no clock and no trigger, only the source's event time:

```yaml
queries:
  per_window: |
    group(clicks, by: {user, start: truncate(ts, "5 minutes")})
      .{user, start, n: count(value), revenue: sum(value.price)}
views:
  per_window: {to: out.ndjson, final: true}
```

A query that can never give a final row is refused before it runs:

```console
$ nq --follow --final 'group(it.{level: level::text}, by: {level}).{level, n: count(value)}' app.ndjson
error: no row of this result is ever final: 'it' has no event time, so that nothing says when no more of its rows come: give it event_time and lateness

1 | group(it.{level: level::text}, by: {level}).{level, n: count(value)}
  |       ^^
```

Where a number comes from:

```console
$ nq why customer_docs '[0].lifetime_value'
71.4   lifetime_value: customer_docs
made of
  orders  2 rows
          0  {"id":11,"customer_id":1,"status":"shipped"}
          2  {"id":13,"customer_id":1,"status":"new"}
  items   4 rows  price, qty, sku
          …
chosen by
  customers  id
  orders     customer_id, id
  items      order_id
```

Seven problems of the kind stream processors are sold for (clicks per window, top pages, sessions, shipping deadlines,
payments at the rate of the moment, account takeover, a customer's document from CDC) are in
[examples/streaming](examples/streaming/) with their data. The one thing they needed that NQL lacked was `sessions`. The pages: in the guide *Following*,
*Views*, *Event time*, *Logs of changes*, *Kafka*; tutorials *A live log*, *A live shop*, *Stream problems*.

## The ten questions

**1. What is a change to each kind of value?** A primitive is set; a struct has changes per field; a list has entries by
id: insert, remove, update, move. Nested lists nest. A link has none: it is not part of the value.
A list without a key still has ids: the byte offset of a line, (partition, offset) of a record, and for
a table without a primary key the row's values and a number among equals. Order is a **place** kept beside the id, a string of bytes
that sorts as the values do, so `sort` gives places and no index ever shifts. The laws (apply after apply is
apply of the two composed; the inverse undoes; `diff` then `apply` gives the target) are property tests in `nql::change`.

**2. How are changes stored compactly?** An append is its rows and nothing else: inside, columns (Arrow-like batches run through the
single-run executor); on the wire, an `append` with the rows' ids left out where they follow. An update names a
path and the new value. The columnar form is designed ([changes.md](streaming-research/changes.md), one table per list level) and **not built** for the wire.

**3. How is lineage carried?** A change carries positions per source (offset, LSN, partition offsets) and the time of the commit. A restart reads
on from them, a reader refuses a gap. Input rows are not carried: `nq why` finds them by the lookups the engine already makes (S20).

**4. First-class or internal?** Internal, and a log of changes is a source (S7, and [both ways written out](#changes-in-queries)).

**5. What goes over the wire?** A header with the type and a stream id, the value, then numbered changes. Debezium events and Postgres' `pgoutput` are
read as sources; NQL's changes are richer (nested), so writing plain Debezium for a nested result means one message per top row.

**6. Which queries stream?** All of them are right. What differs is what is kept and what is computed again, and `nq explain --follow` says so for each part. Not cheap yet:
`recurse`, and functions with no rule of their own.

**7. Time and completeness?** Event time, lateness, idleness and duplicates are facts of a source (S6). A window is a group key (S14): `truncate`,
overlapping `windows`, `sessions`. The planner knows which functions never go backwards, so it works out by itself when a row is final. The clock is a source (S10).

**8. How does the plan express it?** The same LQP and a second evaluator (S5). Per node: what its change is, what it keeps, what it looks up;
the table is in [STREAMING_PLAN.md](STREAMING_PLAN.md#what-each-node-does).

**9. Where does state live?** In memory, as persistent tables; with `state:`, in one SQLite file per view (S19). What is kept is one flat keyed list,
so any package that keeps a keyed list can hold it. State is written before the output, with the output in it (S13), which is what makes
restarts exact without a two-phase commit.

**10. What must the package API gain?** Three traits, [written out in the plan](STREAMING_PLAN.md#5-the-package-api). `Log` opens at a position and gives commits; `Commits` waits for the next and is told what is
stored; `Replica` keeps a value: takes a change and positions, both or neither. A source adds `feed()` to its `Reader`; a place adds `keep()`.
Authors give rows (insert, update, delete), never trees. Six packages do it: files of lines, `changes`, `kafka`, `postgres`, `sqlite`, `clock`.

## Decisions

The branch starts from `packages-spike` at c022035 and holds it up to 6df3e72. Each decision records what was open, the options, the choice and why, and what depends on it. None is
the owner's yet.

**S1. What a query over a changing input means.** Options: a stream of results with its own
semantics; the value of the query over the input so far. Chosen: the second. The executor is
then the oracle for everything here, and a query means the same run once or kept current.
Depends on it: all of it.

**S2. How list elements are named.** Options: by position (as JSON Patch); by value with a count
(Z-sets: DBSP, Differential Dataflow); by an id. Chosen: an id decided by the node that mints
the alignment, with a separate place where the order is the result's own. Positions shift at every
insert; a Z-set forgets order, which NQL's lists have, and names a nested row by its whole
content. Depends on it: every rule, the wire format.

**S3. The shape of a change.** Options: flat relations, one per level (shredding); a tree. Chosen: a
tree, since the ids line up at each axis; the flat form is a layout of the same change, for columns.

**S4. What nodes keep.** Options: each keeps its inputs (DBSP's integrals); one copy of the source's
rows and lookups through the plan. Chosen: the second.

**S5. Another plan or another evaluator.** Options: a plan of deltas made by a rewrite; the same
LQP with a second evaluator. Chosen: the second, after rewrites that a single run gains from too.

**S6. Late rows are a fact of the source,** not of each window, as in Feldera and RisingWave. Beam, Flink and Spark drop them
per window, where a row can be in one view and missing from another. Lost: with a short lateness a late row also misses a total that has no
time in it; so set it long, or name two sources over one topic. A single run drops them too, deciding row by row
against the row's own partition, so that both runs and replays agree.

**S7. Changes are not first-class in queries; a log of them is a source.** Options: a function `changes(x)` that a query can
apply to anything; a log of changes, written by configuration and read as an ordinary list. Tried on real queries, see
[Changes in queries](#changes-in-queries). Chosen: the log. What changed depends on when following started and on how
commits were gathered into steps, so `changes(x)` has no one answer for an input, and S1 would be lost for every query that uses it.

**S8. The rules do not write changes; the engine does.** A rule names the ids it touched and answers whether each was and is
there. From the review: five rules written the other way were wrong on ordinary queries.

**S9. Sums of floats are exact until the end,** in single runs too. A running sum cannot take a number out again
(`1e16 + 1.0 - 1e16` is 0). See [Recommended language changes](#recommended-language-changes).

**S10. The clock is a source** (`now: {package: clock, every: 1s}`), not a function, so a query still reads nothing but its
sources and gives the same for the same input.

**S11. An error in a result does not stop the engine.** What was given last stands until the error goes. Options were ending the view, as
`--follow` does today, or sending the error on.

**S12. Changes on the wire are numbered,** and apply only to the one before. Positions alone show neither a gap nor time passing.

**S13. The state is written before the output, with the output in it.** Options: replaying the logs up to where the output got
(needs logs that can stop at an exact position); a two-phase commit, as Flink; storing the last change with the state.
Chosen: the last. Output waits for the state, at most `every:`.

**S14. A window is a group key; whether rows are final is configuration.** Options: window syntax (Flink, ksqlDB); a function that
opens windows; ordinary keys whose functions are declared monotone. Chosen: the last. `truncate(ts, "5 minutes")` closes by itself
because the planner knows it never goes back. `final: true` on a view, or `--final`, gives each row once; without it the same query
gives a result that changes. A query that can never give a final row is refused before it runs, underlining why.

**S15. `sessions(xs, at:, gap:)` is the one function the seven problems needed.** It gives a list of `{start, end, value}`, as `group`
gives keys and `value`. Everything else was `group`, filters, `sort` and slices.

**S16. Rows that only come are given in the order they arrive** where a source has several partitions, and final rows in the
order they become final. The query's own order holds for a result that is kept.

**S17. Commits that wait are gathered into one step,** up to 64, so that catching up is fast; `every: commit` gives one message for
each, for a log that must show every state.

**S18. A kept table names its rows by a hidden column,** `nq_id`, so a result without a key of its own can be kept too. `key:` adds a
unique index where the result has one.

**S19. State is an SQLite file per view** by default. Against a change log of the same state: 4.4 s against 18 s to load a million
entries, no compaction to run; 67 ms a commit where the log takes 6.5 ms without `fsync`. Any package that keeps a keyed list
can take its place.

**S20. Lineage is what a lookup reads.** `nq why` traces the value at a path down the plan to source rows (*made of*) and names the
fields that chose them (*chosen by*). Options were provenance carried by every row (cost for all, used by few) and none.

**S21. `unique:` holds within a partition.** Options: over all partitions; within each. Chosen: the second, as for lateness. Which of two
copies in different partitions comes first depends on how they were read, so a single run, a followed one and a restarted one could
differ. A producer that sends again sends to the same partition where the record has a key. Lost: copies spread over partitions by
a producer without keys. A null id is no copy of another null.

**S22. A row without a readable event time is set aside,** as a late one is, counted and sent to `late:`. Options: the query's error
where it reads the field; time standing still. A source with `event_time` says every row has one, and one that does not has no window
to be in.

**S23. `nq run` tries again.** Where a place or a source fails, its view starts again as a new run would, after a second, then longer up to a
minute, saying so once. What waiting cannot help (a refused state, an error of the query that stays) ends that view, and the others go on.

**S24. An error in a final row is reported and the row is left out;** the view goes on and `nq` ends with a failure. A final row is given once, so
there is no later moment at which it could be put right.

**S25. A single run may match a link too.** A filter of a link's rows by bounds (`pays[ts < t]` over the link `orders.pays`) was a read of the link and then
a filter. Options: leave it; make it a match, which keeps the bounds. Chosen: the second, except where the source can seek by key, as a
database can. It changes what a plan shows: `match … within %6 < %2 link "pays"` where it said `link`. How plans are displayed is the owner's to confirm.

## Changes in queries

The owner asked whether queries should be able to obtain and apply changes. Each need below was written both ways. `changes(x)` is
imagined: a list of `{op, id, before, after}`, a row per element of `x` that changed. The other way ran: a view writes its log,
`views: {spend: {query: "shop.customers.{id, name, spent: sum(orders.total)}", to: spend.changes}}`, and a source reads it,
`spend_log: {package: changes, path: spend.changes, raw: true}`.

| Need | With `changes(x)` | With a log (ran) |
| --- | --- | --- |
| Orders that were cancelled | `changes(orders)[(before.status != "cancelled" and after.status = "cancelled") ?? false].{order: after.id}` | `orders_log[(before.status != "cancelled" and after.status = "cancelled") ?? false].{order: after.id, n}` |
| A customer's spend passes 1000 | `changes(customers.{id, name, spent: sum(orders.total)})[(before.spent <= 1000 and after.spent > 1000) ?? false].{who: after.name}` | `spend_log[(before.spent <= 1000 and after.spent > 1000) ?? false].{who: after.name}` |
| The history of each order | `group(changes(orders), by: {id}).{id, seen: value.{op, status: after.status}}` | `group(orders_log, by: {id}).{id, seen: value.{n, op, status: after.status}}` |
| The table as it was at message 2 | cannot be said: nothing names a moment | `(group(orders_log[n <= 2], by: {id}).{id, last: value[-1]})[(last.op != "delete") ?? false].(last.after)` |
| Apply changes someone else sends (a CDC topic) | `apply(topic)` | nothing: the source is read as the value it gives, `format: debezium` or package `changes`; or the query above |

- **What `changes(x)` gains:** no log to name, and one query instead of a view and a query. That is its whole advantage: the
  conditions read the same.
- **What it costs:** in a single run it has no answer (everything is new, or nothing is). Followed, its answer depends on timing:
  in the run above an order was inserted as `new` and cancelled moments later, and one step held both, so it was seen as inserted
  `cancelled`. A restart would have to remember it. And every function would have to say what it does with a list that is
  different each time it is read.
- With a log, the moment is pinned down once: `every: commit` writes a message per commit, whoever reads the log gets the same answer
  again, and the log is there for the audit that such queries usually are.

## Recommended language changes

| Change | Before | The spike | Why | What is lost |
| --- | --- | --- | --- | --- |
| **A sum of floats does not depend on order** | added left to right: `sum([1e16, 1.0, -1e16])` is `0.0` | the exact sum, rounded once: `1.0`, as Python's `math.fsum` | the same rows give the same sum in any order, in batches, in parallel, and after rows leave | a few more operations per float |

One change of meaning, and additions to the library. None is syntax.

| Addition | What it is for |
| --- | --- |
| `truncate(ts, "5 minutes")` | takes a multiple, so that a window of any length is a group key |
| `windows(ts, "2 minutes", "1 minute")` | the starts of all windows that hold a time, for windows that overlap |
| `sessions(xs, at: ts, gap: "30 minutes")` | rows of one visit, split at a pause |
| `add(ts, "24 hours")` | a time and a duration, which bounds a join in time so that it can close |
| **functions say whether they are monotone** | a fact of a declaration; it is what lets the planner find when a row is final |

Two things to settle in the language, not done here. Both were met while writing joins:

- **`payments.{id, n: count(rates[currency = currency])}` compares a rate's currency with itself.** Every payment gets all 21 rates and
  nothing is said. What is meant is `payments.(p => {id: p.id, n: count(rates[currency = p.currency])})`, which gives 6, 1 and 1 for the first three.
  Every join written as a filter is one forgotten `p.` away from this. My proposal: a comparison of a name with itself is an error.
- **`xs.{…}[cond]` filters inside each row, not the list.** `(xs.{…})[cond]` is what is nearly always meant. NQL says so in an error where a
  row is a struct, and it is still the first thing one writes.

## Measurements

In full, with how they were taken, in [measurements.md](streaming-research/measurements.md). Four shared cores at 2.3 GHz, so differences under
1.5x are noise. The question that matters is whether the work for a change grows with the change or with the data.

CPU time of one changed row, the median in µs:

| Query | 1,000 rows | 1,000,000 rows | the query run again at 1,000,000 |
| --- | --- | --- | --- |
| a filter | 18 | 27 | 1.1 s |
| each customer with their orders and a sum; an order is added | 67 | 115 | 2.2 s |
| one order deep in one very large document | 40 | 51 | 1.0 s |
| `group` with a count and a sum, 100 groups | 52 | 71 | 1.6 s |
| top 10; one of the ten leaves | 26 | 103 | 0.5 s |
| `max`; the largest goes | 6 | 9 | 0.3 s |
| orders with their payments, two logs; a payment comes | 33 | 70 | 3.7 s |
| `sessions` over a log; an event comes | 22 | 29 | 0.3 s |
| **each row's share of the total** | 3,800 | 8,750,000 | 1.1 s |
| **`join(names, ",")` per group**, 100 groups | 60 | 81,000 | 1.7 s |

- **Mostly it grows with the change.** The two in bold do not: a share of a total changes every row, and is then slower than running the query
  again; `join` has no rule of its own, so its whole group is joined again.
- **The first run** over a million lines of a file, CPU time. Where rows only come they are taken as columns:

  | Query | a single run | `nq --follow` from a pipe | `nq run`, a view with a state | the view again, nothing new |
  | --- | --- | --- | --- | --- |
  | a filter, 249,000 rows | 1.1 s, 18 MB | 1.1 s, 29 MB | 2.3 s, 601 MB | 0.4 s |
  | `group` into 4 | 2.7 s, 1.3 GB | 2.3 s, 46 MB | 4.4 s, 1.4 GB | 0.1 s |
  | `group` into 50,000 | 3.9 s, 1.3 GB | 9.3 s, 1.5 GB | 10.7 s, 1.5 GB | 0.8 s |

  A table with a key or a join goes row by row, and its first step costs 2 to 8 times a single run.
- **The allocator matters.** The first changes after a first run over a million rows cost up to 186 ms with glibc's `malloc` and 0.2 ms with jemalloc. I recommend
  jemalloc for `nq`; the branch does not have it, as it is a new dependency.
- **Memory:** nothing for a filter or projection of a log; the open windows for final rows; else 100 to 135 bytes for each row in each table it is in,
  up to 542 MB for two logs of a million rows joined.
- **Final rows, a million lines piped in, per-minute windows:** 2.2 to 2.6 s of CPU against 2.0 to 2.6 s for the single run, with 35 MB against 1,068 MB.
- **End to end,** the demo above, from a commit in Postgres to the row in the second process: median 33 ms, worst 190 ms; across a kill of either process, median 466 ms,
  worst 1.4 s. 237 commits, seven kills, 209 clicks of which 39 came late and 35 were sent twice: each counted once.
- **Sources:** a million Kafka records counted in 2.9 s; 143,000 to 322,000 changes a second from the Postgres log.
- **Saved state:** a million entries are 166 MB in SQLite and load in 4.4 s; a commit of 1,000 takes 67 ms.
- **Single runs gained** from the rewrites that following needed: a filter by equality over a repeated list went from 7.6 s to 11 ms, a share of a total from 3.1 s to 5.8 ms.
  A join of two logs of 20,000 rows by 3 keys and a stretch of time ran out of 6 GB; it now takes 0.3 to 0.9 s and 77 to 194 MB in the four ways of writing
  it that `tools/streaming/join_memory.py` runs: the bounds in time are searched, not filtered.
- **The same join followed is slow:** 8 to 11 s, and 25 s with 40 payments in reach of each order, at 74 to 165 MB. I had aimed for 10 s, so that
  script reports two of its eight lines as too slow.

## How it was checked

- **One property carries it:** apply the output's change to the old result, and the new result is what a single run gives, order included. It is checked at every
  node of the plan, over the corpus and generated queries, with several kinds of source, bad rows, several partitions in a step, and the state saved and loaded at
  any step. Final rows have a generator of their own: each accepted query gives each row once, equal to the single run's.
- **Kill tests** stop `nq` at random moments, by `kill -9`, Ctrl-C and failing sources and places, over files, SQLite, Postgres and Kafka, and compare the end.
- **The guide's examples** and the seven problems are run by tests.
- **Reviews** went on in rounds, each by a fresh reader who had to show every finding with a run. They are kept in
  [streaming-research/](streaming-research/) (`review-*.md`, `engine-review.md`). They found what the tests did not: the engine was right for one kind of source
  at a time and wrong where kinds met; restarts were right after `kill -9` and lost rows after Ctrl-C; and final rows accepted queries they could not give
  rightly. Nearly every finding is now a test.
- **At the end,** on the final code: 927 Rust tests with a real Postgres and Kafka, none failing, and 35 left out (measurements and what the machine lacks);
  412 of the site; the demo with its seven kills; and the 1,752 queries of the corpus, none differing from the Python implementation. The
  tables of measurements were taken along the way and not all again at the end.

## Bugs found in existing code

| Bug | State |
| --- | --- |
| Sorting by a Postgres enum, pushed to SQL, ordered by its text: `enum('small', 'large')` gave large, small | reported early; fixed in `packages-spike` |
| Tables were not read in primary key order, though D29 says so | done here |
| Text keys were ordered by the database's collation, not by code point as NQL's own `sort` | done here, `COLLATE "C"` |
| A decimal sum failed when a running total overflowed though the sum fits; a float sum gave `inf` for `1e308 + 1e308 - 1e308` | gone with exact sums |
| `type:` could not read some types `nq` prints, such as column names with spaces and Postgres enums | names are fixed here |
| `rows_stream_from_a_thread` of nql-sqlite fails now and then: "database is locked" | open; 1 in 8 on the base commit |
| `cargo clippy -p nql --no-default-features` does not build: `exec` uses `stdlib` | open |

## Known gaps

- **The first run over a table or a join goes row by row,** not through columns: only rows that come and need not be kept do.
- **A value that every row uses,** such as a total, is applied row by row when it changes. It should be one column operation.
- **A followed join takes matched rows one pair at a time,** 20 to 80 µs each, where a single run filters them as columns.
- **A join with a bound on one side only,** followed, walks every row of that side when a row comes late; and a predicate that is no bound still builds each row's whole list in the first step.
- **`recurse`**, `join` and functions without a rule are computed again whole for each touched row. Right, and as slow as a single run.
- **Final rows** are given by the whole row: a nested `group` or `sort` inside a row that is still open waits with it.
- **Kafka** over TLS and with Avro or a schema registry is untested; only a local broker was tried.
- **A topic or file of changes grows without end.** Nothing rewrites it from a new whole value.
- **Postgres** rejects a table keyed by a text over about 2.7 KB, its limit for an index.
- **Account takeover keeps every login,** even with final rows: how far it looks back is worked out from other logins, and only a bound of the row itself
  (`ts >= add(s.ts, "-10 minutes")`) is understood. `nq explain --follow` says so.
- A plain `--follow` of a query that looks back in time (`rates` before a payment) keeps those rows for good; `--final` drops them.
- Compressed CSV and JSON files are read once, not followed.
- No columnar form on the wire.
- **The `late:` file** can get a row twice where a Kafka topic has dropped old records and its reader starts over.

## Before building this for real

1. **One executor, not two.** The spike's second evaluator has a rule per node beside the executor's own code. The bulk path shows the way out:
   rows that come are run by the executor itself, as columns, and the rule only merges what it gives. Extend that to matches and
   tables with keys, and a rule shrinks to *how two results combine*. This is also where the speed is.
2. **Make ids part of the plan.** Which node decides the ids of an alignment is worked out by the engine from the node's kind. It is a fact
   of the plan, as cardinality is: put it on the alignment, and `lqp.md` can state it as an invariant.
3. **Settle the package traits with a third party in mind.** `Log`, `Commits` and `Replica` grew by what each package needed
   (`for_reader`, `open_keeping`, `holds`, `left`, `remembered`). Some of it is Postgres' slots leaking. Write one more source from
   outside (MySQL's binlog, S3 listings) before freezing them.
4. **Keep the oracle test, and port it first.** "Apply the output's change and get what a single run gives, at every node, for random changes" found
   nearly every engine bug. The bugs it could not see were at the edges: positions, restarts, brokers. Those need the kill tests, and
   the engine's guarantees should be written down as invariants beside them.
5. **State behind the engine, not beside it.** State is loaded whole at start and all of it lives in memory. The tables are already
   ordered by bytes, so one can sit on RocksDB or SQLite and read what a step touches. That is the step to views larger than memory.
6. **Many views over one source.** Each view reads its own slot or consumer and keeps its own rows. One log read once, with shared tables, is what a
   server would do. The plan already names equal parts; the sharing is not built.
