# Streaming spike

The report of the streaming spike: what was built, the numbered decisions for the owner
to confirm, and what was found. The design is [STREAMING_PLAN.md](STREAMING_PLAN.md). The
branch starts from `packages-spike` at c022035.

## Decisions

Each records what was open, the options, the choice and why, and what depends on it. None is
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
