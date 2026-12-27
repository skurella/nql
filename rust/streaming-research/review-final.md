# Review: final rows

Code at 93861e8 (`streaming-spike`), release build. Paths are under `rust/crates/`. Each finding was run, most with
`nq` itself; the fixes are proposals and none was built. The tests are at the end; the five named in the table fail
at this commit.

**Something substantive is left.** The core is sound: windows, bounded joins, plain sessions, watermarks and
restarts gave no wrong row in some thousands of runs checked after every step. But three shapes are accepted whose rows are not
final (1, 2, 3), and one bad row stops a stateless view (4). All of 1 to 3 are holes in the
allow-list where it asks "is this read?" and not "is all of it read?".

| | severity | what | test |
| --- | --- | --- | --- |
| 1 | high | A bounded filter whose predicate also reads the whole list of a link: wrong rows | `a_predicate_that_reads_the_whole_list_of_a_link` |
| 2 | high | The sessions of a group read together (count, longest, last, first): wrong rows, or the view ends | `sessions_of_a_group_read_together` |
| 3 | high | "The first of a group" that is not: `value.lines[0]`, groups of groups: a given row changes | `more_than_the_first_of_a_group` |
| 4 | high | One row with an error stops a view whose rows are final as they come: all later rows are lost | by hand |
| 5 | medium | An error that holds only until another log is read ends the view; on the same files some runs fail and some do not | `an_error_for_now_in_a_key` |
| 6 | medium | A join with few keys keeps every pair of a key before the time bound: 8,000 rows a side need over 5 GB, and at 20,000 the kernel kills `nq` | by hand |
| 7 | medium | A step's time grows two or three times with each further step of the query above a match | by hand |
| 8 | low | `explain --follow --final` says times that are not so | by hand |
| 9 | low | `group(orders, by: {})` panics | `a_group_by_nothing` |
| 10 | note | Ordinary queries that are refused | |
| 11 | note | The random test does not see a row given 1 ns early, and hardly sees a window that does not wait | |

The data of the examples: rows of `struct(id: int, k: int, v: int, ts: timestamp)`, `lateness: 0s`, and a link
`orders.pays: {to: payments, on: {k: k}}`. Times are of one day.

## 1. A predicate that reads the whole list of a link

**Where:** `nql/src/maintain/finality.rs:557` (`reached`) and `:617` (`matches`). A way to the match that goes through one of
its filters is taken as bounded, the filter's predicate with it. A link named twice is one node, so in
`pays[ts <= t and v >= max(pays.v)]` the predicate reads the same match, all of it. With `payments[k = o]` written twice
there are two nodes, and it is refused as it should be.

```
orders.{id, t: ts, x: pays[ts <= t and v >= max(pays.v)].id}
```

Input: order (1, k 1, 00:05), order (2, k 1, 00:30); payment (10, k 1, v 3, 00:01), payment (11, k 1, v 1, 00:10). The watermark is 00:10.

    given   {"id":1,"t":"…00:00:05Z","x":[10]}
    then payment (12, k 1, v 9, 00:20) comes
    right   {"id":1,"t":"…00:00:05Z","x":[]}

No word is said. The same with `ts >= max(pays.ts)`, `count(pays) > 2` and `id = pays[0].id`: "the newest payment, if it is
before the order" is a query one writes.

**Fix:** walk on into the predicates of `past` too, and let a predicate reach the match only row by row: through field reads,
functions, `??`, `has_value`, casts and per-row lists of the found row, never through a lift, aggregate, index or other node that
takes the match's last axis as a whole. Anything else is a way past the filter.

## 2. The sessions of a group read together

**Where:** `finality.rs:845` (`sessions_at`, the loop over the root) and `:871` (`of_sessions`). They check that the rows of the
result are sessions, not what else reads the list of sessions. `only_sessions_read` guards the group's members, and stops at the
node of sessions. `of_sessions` also says yes for any list flattened beside sessions, as a field of the same struct.

```
longest:   flatten(group(clicks, by: {user}).{user, s: sessions(value, at: ts, gap: "1 minute").{start, end, n: count(value)}}
             .(s[n = max(s.n)].{user, start, n}))
numbered:  flatten(group(clicks, by: {user}).{user, s: sessions(value, at: ts, gap: "1 minute")}.(s.{user, start, of: count(s)}))
```

Input: clicks (ann, 10:00:00), (bob, 10:30:00); then (ann, 10:40:05), (ann, 10:40:10), (bob, 11:00:00).

    longest   given   ann 10:00:00 n 1; bob 10:30:00 n 1; ann 10:40:05 n 2
              single  ann 10:40:05 n 2; bob 10:30:00 n 1; bob 11:00:00 n 1
    numbered  given   ann 10:00:00 of 1, then "error: final rows: a row not given yet changed as rows that nothing needs left", exit 3
              single  ann 10:00:00 of 2, …

The internal error comes when another session of the user is open as one closes. `sort(s, by: desc(start))[:1]` and `max(s.end)` are wrong in the same
way. `s[0].start`, `n: names` flattened beside `s`, `union_all(s.start, s.end)` and `[s[0], s[-1]]` end the view at once
("a row came that nothing says the end of").

**Fix:** below the node of sessions, allow only what gives for each session from that session: field reads, struct, projection, filter,
function, aggregate and `apply` whose context includes the axis of sessions; a lift only where it repeats over rows inside
a session. In `of_sessions`, follow the list that is flattened, not any field of the struct it came with (`of(input)`
of a projection and `any` of a struct's fields are too wide).

## 3. "The first of a group" that is more than the first

**Where:** `finality.rs:652` (`first_of_groups`). Two holes:

- `Operation::Index` (`:708`) is taken as the group's first member whatever its depth. `value.lines[0]` is the first line of
  *each* member, and grows with the group.
- `GroupBy` (`:681`) is refused where its input is members, not where it *holds* them: a group of groups, whose first
  group has members that go on coming.

```
group(orders, by: {k}).{k, first: value.tags[0]}        with rows of struct(id: int, k: int, tags: list(text))
```

Input: (1, k 1, ["a", "b"]), then (2, k 1, ["c"]).

    nq --follow --final   {"k":1,"first":["a"]}, and nothing more; explain says "each row as it comes"
    nq run, final: true   the same row, then "a row of the result changed; a file of lines holds rows that only come", tried again for ever
    single                {"k":1,"first":["a","c"]}

Also wrong: `value.(lines[0].sku)`; `group(orders.{k, m: names[id = k]}, by: {k}).{k, z: value.m[0].n}`; `group(group(orders, by: {k, q}), by: {k}).{k, x: value[0]}`
and `…{k, x: value[0].value.id}`. No event time is needed, so it is met by plain files.
`nq --follow --final` drops the change of the row without a word (`nq/src/output.rs`): it should at least fail there.

**Fix:** accept `Index` only at the depth of the groups (`depth == 1`, the list being the member list itself), and return false for a
`GroupBy` whose input or key is in `holds`. `output::came` and `Kept` should end a view of final rows whose change is not an insert.

## 4. One row with an error stops a view whose rows are final as they come

**Where:** `nql/src/session/follow.rs:358`: `Finality::Arrival` runs the plain view, whose errors stay. S24 says that an error in a final row is
reported, the row left out, and the view goes on. That is so only of `Closing`. Which of the two a query gets depends on the
partitions: a log of one partition is `Arrival`, the same log in two is not.

```
orders.{id, x: 10 // v}
```

Input, one at a time: (1, v 1), (2, v 0), (3, v 2), (4, v 5).

    nq --follow --final     {"id":1,"x":10}, "error: division by zero", then nothing, and it goes on running
    nq run, final: true     {"id":1,"x":10}, "stopped at row 56: rows only come, so this error stays"; the same after a restart
    right, by S24           1, 3 and 4 given, 2 reported

Where the bad row comes with others in one step, good rows before it are lost too: of eight rows in a file with two bad ones, none was given. The first command is the worse:
`nq --follow` without `--final` ends with exit 3, with it `nq` stays up and looks well. `orders[10 // v > 1].{id}` is the same.

**Fix:** give `Arrival` rows the errors of `Closing`: `passes_errors` and `by_row` for the view, and drop each inserted row that
holds an error into `left_out`. Or run `Closing` with a wait of `ALWAYS`.

## 5. An error that holds only until another log is read ends the view

**Where:** `nql/src/maintain/closing.rs:620` (`advance`). An error of a group's key or of a flattened list makes the whole list one, and
`advance` ends the view for it. But a key made of a match can be an error only for now: the first step has what one log gave,
and the other log's thread is a moment later. The review before this one had the same of a predicate (its 8), which is mended.

```
group(orders.{ts, t: ts, rate: pays[ts <= t][-1]!.v}, by: {w: truncate(ts, "1 minute"), rate}).{w, rate, n: count(value)}
```

Input, both files whole from the start: orders at 00:05, 00:30, 01:30; payments (v 5, 00:02), (v 5, 01:42). Every order has a rate.

    single                      two rows, no error
    nq --follow --final, 6 runs 4 ended with "… is not optional, but found null" (exit 3), 2 did not

`p: 10 // count(pays[ts <= t])` as a key does it too (2 of 6), and a flattened list that can be an error:
`flatten(orders.{t: ts, i: id, l: lines, n: count(pays[ts <= t])}.(l[10 // n > 0].{t, i, sku}))`. Under `nq run` the error is taken as the query's own, so the view is ended, not tried again.
No wrong row is given.

**Fix:** as for predicates: an error of a key belongs to the row it is of. Leave the member out of the groups while its key is an error, and
report it when its own time has passed. Smaller: hold the list's error until the watermarks have passed every row there is, as nothing is given
while the list is an error; end only then. Smallest: refuse a key or a flattened list that reads a match and can be an error.

## 6. A join with few keys keeps every pair of a key

This is what the kernel killed at 04:46:20 and 04:46:35 UTC: twice `nq before`, over
two files of 20,000 rows with **three** different keys, no options but `event_time: ts, lateness: 0s`.
The one at 04:44 was by all signs `nq run` of seven views of the same files, four of them joins like this one; I did not see it die.

```
before:  orders.{id, t: ts, o: k, x: count(payments[k = o and ts < add_seconds(t, -60) and ts > add_seconds(t, -120)])}
```

Rows every 10 s, `k` = `i % 3`. Each result is a count of 2. Under a limit of 5 GB of address space:

| rows a side | pairs of equal keys | `nq before` (one run) | `nq --follow --final before` |
| --- | --- | --- | --- |
| 1,000 | 0.33 million | 131 MB, 0.3 s | 530 MB, 6 s |
| 2,000 | 1.3 million | 484 MB, 0.8 s | 2.0 GB, 29 s |
| 4,000 | 5.3 million | 1.9 GB, 2.6 s | not one row in 14 s |
| 6,000 | 12 million | 3.5 GB, 6.7 s | |
| 8,000 | 21 million | **aborts** at the 5 GB I allowed ("memory allocation … failed"), after 4,096 rows of output | |
| 20,000 | 133 million | killed by the kernel at 11 to 13 GB, after 4,096 rows of output | no row in 40 s |

What grows is rows × rows of a key. The match is by the equal field alone; each order gets the list of *all* payments of its key, about 350 bytes a pair in
a single run and 1.5 KB a pair followed, and only then does the filter on time look at them. Nothing refuses it: the plan has no bound on
a match, `explain` says "grows with the input" and not "with the pairs", and memory is asked for until the kernel ends the process, with part of the result already
written. Few keys are ordinary: `rates[currency = p.currency and ts <= p.ts]` of `examples/streaming/payments-eur` has three. With 300 keys the same 20,000
rows took 6 s and little memory. In steady running it is small, as rows leave; it is the first read of a log, and any catching up, that pays.

**Fix:** let the match carry the bounds that `finality::bounds` already finds: keep its target by key *and then time*, and take the range. The tables are
ordered, so it is a range read in the engine; the batch executor can sort each key's rows by time and search. Until then, give the filter the rows of a
key one at a time in the batch run in place of building the list, and say "rows times rows of a key" in `explain`.

## 7. Whether a list is an error is asked again and again

**Where:** `nql/src/maintain/lookup.rs:166` (`above_absence`), from `absent` (`:209`). Above the rows a node works on, "is this list null or an error"
asks all of its inputs, which ask all of theirs. `row_absence` keeps its answers for the step; this way keeps none, so a node that is
reached on many ways is asked on each of them. The time grows with the number of ways through the plan, not with its size. Not only of final rows, but they ask the most.

```
orders.{t: ts, x: pays[ts < t][v != 5][v != 6]….id}
```

20 rows in each log, CPU time of the whole run:

| filters after the first | `--final` | the same in `group(…, by: {w: truncate(ts, "10 seconds")}).{w, x: value.x}` | that, followed without `--final` |
| --- | --- | --- | --- |
| 6 | 0.01 s | 0.04 s | 0.01 s |
| 8 | 0.13 s | 0.34 s | 0.03 s |
| 10 | 0.68 s | 2.4 s | 0.20 s |

A generated query of 900 characters (three fields of matches, two of them over two hops, then `windows` and a group; it is the last test below) takes 35 s for 12 steps of some thirty rows.
A few of several hundred generated queries were like that. A single run of them takes no time to see.

**Fix:** keep `above_absence` by node, path and time for the step, as `row_absence` is.

## 8. What `explain --follow --final` says

Checked against `nq status` on 20,000 rows of 300 keys, one row every 10 s. Right: what is kept for one window or one join is given back: 1 row of each source for the plain join, one group for `plain`,
2 for the sliding window, 40 clicks for the five open sessions. Not right (`nq/src/explain.rs:101`):

- **Bounds before the row.** For `ts < add_seconds(t, -60)` it says a row is final "when the watermarks pass `ts - 1m` of its row". It waits for `ts`
  (`Closing::new` takes the greater of 0). Of a window: "pass -1m past the end of its window". Fix: use `ahead.max(0)` for the row's own wait.
- **"0ms past the end of its window"** for `ts <= t`: the 1 ns of `<=`, which `moved` takes away and `length` does not.
- **How long a matched row is kept, under a window.** For a window of a day it says "a row of pays until no row that looks at it is open: 1m after its ts".
  It is kept until the day's window closes: 11,366 rows of `pays` and 7,744 of `orders` in the state, where a minute is 6. Fix: with a window, say "until the window of the last row that looks at it closes".
- **The `keeps` lines** are of the plain view: "grows with the input" and "its rows are kept", where `--final` keeps one window. The line below ("what is kept for a row goes when it is given") contradicts them. With `--final` asked, they should
  be of the closing view.

## 9. `group(orders, by: {})` panics

`finality.rs:379` ("the key of a group is a struct"): the key of a group by nothing is a literal. `nq explain --follow`, with `--final` or without, and `nq --follow --final` print a
panic and exit 3. Fix: `let … else { return the refusal }`; there it is one value over all rows.

## 10. Ordinary queries that are refused

None is wrong, but each is something one would write:

- **Sessions of filtered or projected rows**: `group(clicks[not bot], by: {user}).(sessions(…))` and `group(orders.{ts, z: v % 2}, by: {z}).(sessions(…))`. "Sessions are final where they are of a group of a source's rows."
  Of all of these it is the one most worth accepting.
- **The order of a key's fields**: `by: {d: date(ts), h: hour(ts)}` is accepted, `by: {h: hour(ts), d: date(ts)}` is refused (`window` returns at the first field that comes again; it should
  look at all fields first). Likewise `by: {d: date(ts), w: truncate(ts, "hour")}` waits for the end of the day and `{w, d}` for that of the hour: take the window that ends first.
- **Two logs in the same window**: `payments[k = o and truncate(ts, "hour") = truncate(t, "hour")]`. Both equalities become the match's key, and what is left has no bound; the message then asks for a bound that is there. Through a link (`pays[truncate(…) = truncate(…)]`) or
  with a third condition it is accepted. `payments[k = o and ts = t]` is the same.
- **A filtered log joined**: `payments[v > 0][k = o and ts <= t]`, as a named query `paid` would be. `payments[k = o and v > 0 and ts <= t]` is accepted.
- **A second hop by a field of the found row**: `payments[…].{p: id, y: items[id = p and ts <= t]}`; by links it is accepted.
- For a query named in `nq.yaml` the message underlines the name only, so that the words "this" in it say nothing.

## 11. The random test

`final_shapes.rs` compares the rows at the end of a run. A row given early is found only if a later row happened to change it. With 1,500 shapes, on the engine changed by hand:

| change | `final_shapes` | the test below, 100 queries of 6 seeds |
| --- | --- | --- |
| none | 0 fail | 0 fail |
| a row given 1 ns early (`at + ahead - 1`) | **0 fail** | 2 |
| a session given 1 ns early | **0 fail** | 3 |
| `<=` bounded as `<` | **0 fail** | 2 |
| a window that does not wait for what its rows match | 2 of 1,500 | 7 |
| matched rows forgotten without waiting for their readers | 22 | 15 |
| matched rows forgotten 1 ns early | **0 fail** | 1 |
| a row given twice | 92 | 66 |
| a row given 1 ns late | 15 | 9 |

It has no check of "as early as claimed" either. Two cheap additions, both in the test below: after each step, compare what was given with single runs over the rows so far *and a few rows that may still come*, their
times at and just past each partition's watermark; and ask that every row whose claimed time the watermark has passed has been given. It also generates no link named twice, no list of
sessions read twice, no `first` of a group, no errors, and no log of one partition whose rows are final as they come: findings 1 to 5.

## What held up

- **Some 990 generated queries** that are accepted, 10 seeds each (13 steps, one to three logs of one to three partitions, lateness of 0, 5 and 20 s, one log quiet in some runs, a link's
  copy of a log behind the log itself, state saved and loaded at every step in a third), and some 150 by hand. After *every* step what was given was
  compared with a single run over the rows so far and with two runs over those and rows that may still come, and asked for as early as claimed. No failure but the findings.
  The rows had infinite floats, NaN, -0.0, texts with zero bytes and null keys; the queries predicates that raise, bounds with `or` and `??`, `distinct`, bounds of times cut and moved on both sides, one and two hops, `windows`, sliding
  windows further apart than long, sessions with a gap of 0 and `by: {}`, groups in groups, and filters whose rows come and go as matched rows leave.
- **Predicates that raise** are the row's: reported once, when the row is final, the others given. `false and error` is false whatever the order.
- **Event times that are dates**: windows of a day, week, month, quarter and year, joins and sessions, 12 queries over 300 rows a log.
- **The seven problems.** For the six over logs, with `final: true`, a state, and `nq run` killed (`kill -9`) 6 to 11 times each while 400 to 1,200 rows a log were appended, some too late, two seeds: no row twice, none wrong, none missing
  but those the last row leaves open. The state at the end was a few entries, but for account takeover, which keeps every login as its page says, and payments in EUR, which keeps every rate, as `explain` says.
  Customer-360 reads logs of changes and is refused, rightly.
- **`idle` and `max_ahead` with kills**: two logs with `idle: 1s`, `max_ahead: 5s`, `lateness: 1s`, times about the real clock, 19 kills in 80 s: every row was either given once or set aside, never both, and each row matched
  exactly the rows that were not set aside.
- **What is kept** did not grow over 240 steps for 60 generated queries, but where a bound from below is missing.
- `nq run --once` gives only what the watermarks have passed, and goes on from there; standard input that ends gives everything.
- `tables_once`, by reading: it moves only a link without `on` that repeats one struct over all rows of a context, and changes no rows.
- Several matches of one log with different bounds, a log matched with itself, and bounds that lie wholly before the row.

## Not covered

- Kafka and Postgres themselves. By reading: a partition that is new in a running topic may bring rows older than the source's watermark; without `idle` the facts keep them, a single run has them, and
  `Closing::take_in` leaves them out and counts them ("rows came after the rows they belong to were given"). That is said, but it is a final row that differs from a single run.
- `tables_once` with a database that is followed, `recurse` and computed links beside logs.
- Times at the ends of the range, and `lateness` near them.
- State stores other than SQLite.

## The tests

`crates/nql/tests/review_final.rs`. `cargo test --release -p nql --test review_final` runs the five that fail, and the generated ones with 100 queries. `NQL_GEN=2000 NQL_GSEED=21 NQL_SEEDS=10 … generated_queries -- --nocapture`
makes queries and prints each that is wrong (`QUIET=1` only those); `NQL_UNBOUNDED=1` adds finding 1 to them. `NQL_Q='…' … by_hand` runs one query, `NQL_FILE` those of a file, `NQL_LOG=1` with its steps.
`growth` prints what is kept by quarters of a long run. The slow query of finding 7:

```
group(flatten(orders[has_value(q)].{t: ts, ts, i: id, o: k, x: same[ts <= t and not (v = 2)].id, y: sort(flatten(pays[ts < add_seconds(t, -12) and add(ts, "1 seconds") >= add_seconds(t, -6) and v >= (max(pays[ts < add_seconds(t, -12) and add(ts, "1 seconds") >= add_seconds(t, -6)].v) ?? 0)].(goods[add_seconds(t, 4) >= ts and add_seconds(ts, -5) >= add_seconds(add_seconds(truncate(t, "5 seconds"), 3), -15)])), by: {v: desc(v), id})[:2].id, z: (flatten(pays[ts < add_seconds(t, -1) and ts > add_seconds(add_seconds(t, -5), -6)].(goods[ts <= add(t, "-1 seconds")]))[-1]).id}.(windows(ts, "10 seconds", "1 seconds").{w: it, i, o, t, x, y, z})), by: {w, x}).{w, x, n: count(value), ids: value.i, y: value.y, z: value.z}
```

The changed engines of finding 11, each one line: `closing.rs` `take_in`: `at.saturating_add(self.ahead) - 1`, or `+ 1`; `note_groups`: `Some(closed)`; `note_sessions`: without the last `saturating_add(1)`; `goes`: `let other = last`, or
`last` less 1; `step`: without `given.insert`. `finality.rs` `bounds`: `"<=" | "=" => Some(ahead)`.

```rust
//! A review of final rows. A closing view is driven by hand: rows of logs in
//! partitions, late ones left out as the facts say, and the least watermark
//! after each step. After every step:
//! - every row given so far must be a row of the single run over what came, and
//!   over what came with other rows that may still come (`FUTURES` tries, their
//!   times about the watermark);
//! - every row whose time, as `Until` claims it, has passed must have been given;
//! and at the end what was given is the single run, as a multiset.
//!
//! `NQL_Q` runs one query, `NQL_SEEDS` how many seeds, `NQL_GEN` how many
//! generated queries, `NQL_FROM` the first seed.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;

use nql::change::{Change, Entry, Held, Key as Id};
use nql::maintain::{
    Closing, Finality, Passed, SourceChange, SourceId, Until, View, ViewOptions, Window,
};
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Facts, Feed, Log, Names, TableChange, Wanted};
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % n.max(1) as u64) as usize
    }
    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[derive(Clone)]
struct Told {
    name: &'static str,
    parts: usize,
    /// What a read gives, by partition.
    read: Arc<std::sync::Mutex<Vec<Vec<Value>>>>,
}
struct NoLog;
impl Log for NoLog {
    fn open(&self, _: &[Wanted], _: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        struct Nothing;
        impl Commits for Nothing {
            fn next(&mut self, _: Duration) -> Result<Commit> {
                Ok(Commit::default())
            }
        }
        Ok(Box::new(Nothing))
    }
    fn describe(&self) -> String {
        "by hand".into()
    }
}
impl Reader for Told {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let parts = self.read.lock().unwrap().clone().into_iter().enumerate();
        let batches = parts.map(|(part, rows)| Ok(Batch::of_partition(part as i64, rows)));
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }
    fn describe(&self, _: &Request) -> String {
        "by hand".into()
    }
    fn arrives(&self) -> bool {
        true
    }
    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(NoLog),
            table: self.name.to_string(),
            names: Names::Given,
            grows: self.parts == 1,
            appends: self.parts > 1,
        })
    }
}

fn named(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}
fn row_type() -> NqlType {
    NqlType::structure(row_fields(), false)
}
fn row_fields() -> Vec<FieldDef> {
    let sub = NqlType::structure(
        vec![field("sku", named("int")), field("ts", named("timestamp"))],
        false,
    );
    vec![
        field("id", named("int")),
        field("ts", named("timestamp")),
        field("k", named("int")),
        field("q", optional(named("int"))),
        field("v", named("int")),
        field("s", named("text")),
        field("f", named("float")),
        field("lines", list(sub)),
        field("day", named("date")),
    ]
}

const START: i64 = 1_700_000_040;
/// Times are in half seconds.
fn at(half: i64) -> Timestamp {
    Timestamp {
        secs: START + half.div_euclid(2),
        nanos: (half.rem_euclid(2) * 500_000_000) as u32,
    }
}

#[derive(Clone, Debug)]
struct Sent {
    at: i64,
    id: Id,
    row: Value,
}

fn row(rng: &mut Rng, id: i64, half: i64, step: i64) -> Value {
    let lines = (0..rng.below(3)).map(|n| {
        Value::Struct(vec![
            Value::Int(n as i64),
            Value::Timestamp(at(half - rng.below(30) as i64)),
        ])
    });
    let lines = lines.collect();
    let _ = step;
    Value::Struct(vec![
        Value::Int(id),
        Value::Timestamp(at(half)),
        Value::Int(rng.below(3) as i64),
        match rng.below(4) {
            0 => Value::Null,
            n => Value::Int(n as i64 - 1),
        },
        Value::Int(rng.pick(&[0, 0, 1, 1, 2, 3, 5])),
        Value::Text(rng.pick(&["a", "a\0", "a\0b", "", "b", "\0", "1"]).into()),
        Value::Float(rng.pick(&[
            0.0,
            -0.0,
            1.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            2.0,
        ])),
        Value::List(lines),
        Value::Date((at(half).secs.div_euclid(86_400)) as i32),
    ])
}

pub struct Kind_ {
    name: &'static str,
    parts: usize,
    /// In half seconds.
    late: i64,
}

struct Hold {
    name: &'static str,
    late: i64,
    latest: Vec<Option<i64>>,
    offsets: Vec<usize>,
    read: Arc<std::sync::Mutex<Vec<Vec<Value>>>>,
    rows: Vec<Vec<Value>>,
    sent: Vec<(usize, i64, Id, Value)>,
    next: i64,
}

/// One reading of a log: a source of the view, as each has its own.
struct Reading {
    id: SourceId,
    of: usize,
    taken: usize,
    latest: Vec<Option<i64>>,
}

/// The log that a source of this name, a link's too, reads.
fn log_of(name: &str) -> &str {
    match name {
        "pays" | "pays2" => "payments",
        "same" | "order" => "orders",
        "goods" => "items",
        other => other,
    }
}

impl Hold {
    fn mark(&self) -> Option<i64> {
        let least = self.latest.iter().copied().min().flatten();
        least.map(|l| l - self.late)
    }
    /// The row, where it is not late.
    fn take(&mut self, part: usize, half: i64, row: Value) -> Option<(Id, Value)> {
        if self.latest[part].is_some_and(|latest| half < latest - self.late) {
            return None;
        }
        self.latest[part] = self.latest[part].max(Some(half));
        self.offsets[part] += 1;
        let id = match self.latest.len() {
            1 => Id::index(self.offsets[part]),
            _ => Id::tuple(&[Id::index(part), Id::index(self.offsets[part])]),
        };
        self.rows[part].push(row.clone());
        self.sent.push((part, half, id.clone(), row.clone()));
        Some((id, row))
    }
}

pub struct World {
    catalog: SchemaCatalog,
    holds: Vec<Hold>,
}

fn names() -> Value {
    let rows = (0..3).map(|id| Value::Struct(vec![Value::Int(id), Value::Int(id * 10)]));
    Value::List(rows.collect())
}

impl World {
    pub fn new(kinds: &[Kind_]) -> World {
        let mut catalog = SchemaCatalog::new();
        let mut holds = Vec::new();
        let records: BTreeMap<&str, nql::package::Record> = kinds
            .iter()
            .map(|kind| {
                (
                    kind.name,
                    record(&format!("row of {}", kind.name), row_fields()),
                )
            })
            .collect();
        let mut sources: BTreeMap<&str, Source> = BTreeMap::new();
        for kind in kinds {
            let read: Arc<std::sync::Mutex<Vec<Vec<Value>>>> = Arc::default();
            let source = Source::new(
                list(records[kind.name].ty()),
                Told {
                    name: kind.name,
                    parts: kind.parts,
                    read: read.clone(),
                },
            );
            let mut options = Options::new()
                .with("event_time", "ts")
                .with("lateness", format!("{}ms", kind.late * 500));
            let source = Facts::take(&mut options).unwrap().apply(source).unwrap();
            sources.insert(kind.name, source.clone());
            catalog.register_source(kind.name, source);
            holds.push(Hold {
                name: kind.name,
                late: kind.late,
                latest: vec![None; kind.parts],
                offsets: vec![0; kind.parts],
                read,
                sent: Vec::new(),
                rows: vec![Vec::new(); kind.parts],
                next: 0,
            });
        }
        let ty = NqlType::structure(
            vec![field("id", named("int")), field("n", named("int"))],
            false,
        );
        catalog.register("names", list(ty), names());
        for (from, link, to, many, on) in [
            ("orders", "pays", "payments", true, vec![("k", "k")]),
            (
                "orders",
                "pays2",
                "payments",
                true,
                vec![("k", "k"), ("q", "q")],
            ),
            ("orders", "same", "orders", true, vec![("k", "k")]),
            ("payments", "goods", "items", true, vec![("k", "id")]),
            ("payments", "order", "orders", false, vec![("k", "id")]),
        ] {
            let ty = match many {
                true => sources[to].ty.clone(),
                false => optional(records[to].ty()),
            };
            records[from].relate(link, ty, &sources[to], &on);
        }
        World { catalog, holds }
    }

    fn build(&self, query: &str) -> std::result::Result<Built, String> {
        let ast = nql::syntax::parser::parse(query).map_err(|e| e.message)?;
        let functions = nql::stdlib::function_catalog();
        let types = nql::stdlib::types::type_catalog();
        Builder::new(&self.catalog, &functions, &types)
            .build(&ast)
            .map_err(|e| e.message)
    }

    /// The value of a run over `rows`, by source and partition, errors in it.
    fn single(&self, built: &Built, rows: &[Vec<Vec<Value>>]) -> Value {
        for (hold, rows) in self.holds.iter().zip(rows) {
            *hold.read.lock().unwrap() = rows.clone();
        }
        // Without errors: the batch executor.
        let run = nql::exec::Executor::new(&self.catalog).execute(&built.plan, built.root);
        if let Ok(value) = run {
            return value;
        }
        let options = ViewOptions {
            whole: true,
            moves: None,
            every_node: true,
        };
        let mut view =
            View::as_built(&built.plan, built.root, &self.catalog, options).expect("a view");
        view.step(Vec::new()).expect("a step");
        view.value().to_value()
    }

    fn rows(&self) -> Vec<Vec<Vec<Value>>> {
        self.holds.iter().map(|h| h.rows.clone()).collect()
    }
}

fn has_error(value: &Value) -> bool {
    match value {
        Value::Error(_) => true,
        Value::Struct(fields) => fields.iter().any(has_error),
        Value::List(items) => items.iter().any(has_error),
        _ => false,
    }
}

fn counted(value: &Value) -> std::result::Result<(BTreeMap<String, usize>, usize), String> {
    let Value::List(rows) = value else {
        return Err(format!("{value:?}"));
    };
    let (mut found, mut errors) = (BTreeMap::new(), 0);
    for row in rows.iter() {
        match has_error(row) {
            true => errors += 1,
            false => *found.entry(format!("{row:?}")).or_insert(0) += 1,
        }
    }
    Ok((found, errors))
}

struct Finals {
    closing: Closing,
    sources: Vec<(SourceId, String)>,
}

pub enum Made {
    Arrival,
    Refused(String),
}

fn finals(world: &World, built: &Built) -> std::result::Result<(Finals, Until), Made> {
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let view = View::new(&built.plan, built.root, &world.catalog, options)
        .map_err(|e| Made::Refused(e.0))?;
    match view.finality() {
        Finality::Never(never) => Err(Made::Refused(never.why)),
        Finality::Arrival => Err(Made::Arrival),
        Finality::Watermark(until) => {
            let closing = View::closing(&built.plan, built.root, &world.catalog, until.clone());
            let mut closing = closing.map_err(|e| Made::Refused(e.0))?;
            closing.note_changes();
            let sources = closing
                .sources()
                .map(|s| (s.id, s.name.to_string()))
                .collect();
            Ok((Finals { closing, sources }, until))
        }
    }
}

type Saved = BTreeMap<(String, Vec<u8>), Vec<u8>>;

fn given_of(change: Option<Change>) -> Vec<Value> {
    match change {
        None => Vec::new(),
        Some(Change::Set(Held::List(rows))) => rows.values().map(Held::to_value).collect(),
        Some(Change::List(list)) => list
            .entries()
            .iter()
            .map(|(_, entry)| match entry {
                Entry::Insert { value, .. } => value.to_value(),
                other => panic!("final rows only come: {other:?}"),
            })
            .collect(),
        Some(other) => panic!("final rows only come: {other:?}"),
    }
}

fn less(a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>) -> Option<String> {
    a.iter()
        .find(|(row, n)| b.get(*row).copied().unwrap_or(0) < **n)
        .map(|(row, _)| row.clone())
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Did {
    pub rows: usize,
    pub early: usize,
    pub most: usize,
    pub last: usize,
    /// The most that was kept, by quarter of the run.
    pub quarters: [usize; 4],
    pub errors: usize,
}

/// When a row that shows its anchor's time `t`, or its window's start `w`, is
/// claimed to be final; in half seconds.
fn claimed(until: &Until, ty: &NqlType, row: &Value) -> Option<i128> {
    let Kind::List(rows) = &ty.kind else {
        return None;
    };
    let record = rows.item.kind.as_struct()?;
    let Value::Struct(fields) = row else {
        return None;
    };
    let nanos = |name: &str| match &fields[record.field_index(name)?] {
        Value::Timestamp(t) => Some(i128::from(t.secs) * 1_000_000_000 + i128::from(t.nanos)),
        _ => None,
    };
    let ahead = until
        .matched
        .iter()
        .map(|m| m.ahead)
        .max()
        .unwrap_or(0)
        .max(0);
    if let Some(sessions) = until.sessions {
        return Some(nanos("end")? + sessions.gap + 1);
    }
    match until.groups {
        None => Some(nanos("t")? + ahead),
        Some((_, _, span, offset)) => {
            let start = nanos("w")?;
            let seconds = |l| match l {
                nql::types::time::Length::Seconds(s) => Some(i128::from(s) * 1_000_000_000),
                _ => None,
            };
            Some(
                ahead
                    + start
                    + match span {
                        Window::Instant => 1 - offset,
                        Window::Truncated(l) => seconds(l)?,
                        Window::Sliding { size, .. } => seconds(size)?,
                    },
            )
        }
    }
}

pub struct How {
    pub steps: usize,
    pub futures: usize,
    pub load: bool,
    /// Whether each step is checked; else only what is kept is looked at.
    pub check: bool,
}

pub fn run(query: &str, seed: u64, how: &How) -> std::result::Result<Did, String> {
    let mut rng = Rng::new(seed);
    let kinds: Vec<Kind_> = ["orders", "payments", "items"]
        .into_iter()
        .map(|name| Kind_ {
            name,
            parts: 1 + rng.below(3),
            late: rng.pick(&[0, 0, 10, 40]),
        })
        .collect();
    let mut world = World::new(&kinds);
    let built = world.build(query).map_err(|e| format!("build: {e}"))?;
    let (mut finals, until) = match finals_of(&world, &built) {
        Ok(made) => made,
        Err(e) => return Err(e),
    };
    let ty = built.plan.nodes[built.root.index()].output_type.clone();
    let mut log = String::new();
    let mut did = Did::default();
    let mut given: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors = 0;
    let mut saved = Saved::new();
    let mut clock = 0i64;
    let mut readings: Vec<Reading> = Vec::new();
    let quiet = rng.below(8);
    let head = format!(
        "{query}\n  seed {seed} load {} kinds {:?}",
        how.load,
        kinds
            .iter()
            .map(|k| (k.name, k.parts, k.late))
            .collect::<Vec<_>>()
    );
    let result = catch_unwind(AssertUnwindSafe(|| -> std::result::Result<(), String> {
        for step in 0..=how.steps {
            let over = step == how.steps;
            clock += rng.below(12) as i64;
            let mut changes: Vec<(SourceId, SourceChange)> = Vec::new();
            if step == 0 {
                for (id, name) in &finals.sources {
                    let of = world.holds.iter().position(|h| h.name == log_of(name));
                    let Some(of) = of else { continue };
                    let latest = vec![None; world.holds[of].latest.len()];
                    readings.push(Reading {
                        id: *id,
                        of,
                        taken: 0,
                        latest,
                    });
                    changes.push((
                        *id,
                        SourceChange::Table(TableChange::Append {
                            part: 0,
                            rows: Vec::new(),
                        }),
                    ));
                }
            }
            for (index, hold) in world.holds.iter_mut().enumerate() {
                if !readings.iter().any(|r| r.of == index) || quiet == index && step % 5 != 0 {
                    continue;
                }
                for _ in 0..rng.pick(&[0, 1, 1, 2, 3, 6]) {
                    let part = rng.below(hold.latest.len());
                    let back = match rng.below(4) {
                        0 => hold.late,
                        1 => rng.below(hold.late as usize + 1) as i64,
                        _ => 0,
                    };
                    let half = clock.max(hold.latest[part].unwrap_or(0)) - back;
                    let row = row(&mut rng, hold.next % 9, half, 0);
                    hold.next += 1;
                    if let Some((_, row)) = hold.take(part, half, row) {
                        log += &format!("    {} {part}: {}\n", hold.name, shown(&row));
                    }
                }
            }
            // Each reading takes some of what its log has.
            for reading in &mut readings {
                let sent = &world.holds[reading.of].sent;
                let left = sent.len() - reading.taken;
                let more = match (over, rng.below(3)) {
                    (true, _) | (_, 0) => left,
                    (_, 1) => rng.below(left + 1),
                    _ => left.saturating_sub(1),
                };
                for (part, half, rid, row) in &sent[reading.taken..reading.taken + more] {
                    let latest = &mut reading.latest[*part];
                    *latest = (*latest).max(Some(*half));
                    let rows = vec![(rid.clone(), row.clone())];
                    changes.push((
                        reading.id,
                        SourceChange::Table(TableChange::Append {
                            part: *part as i64,
                            rows,
                        }),
                    ));
                }
                reading.taken += more;
                log += &format!(
                    "    {:?} at {} of {}\n",
                    reading.id, reading.taken, world.holds[reading.of].name
                );
            }
            let marks = readings.iter().map(|r| {
                let least = r.latest.iter().copied().min().flatten();
                least.map(|l| l - world.holds[r.of].late)
            });
            let mark = marks.min().flatten();
            let passed = match (over, mark) {
                (true, _) => Passed::Everything,
                (_, None) => Passed::Nothing,
                (_, Some(half)) => Passed::Time(at(half)),
            };
            log += &format!("  step {step} watermark {mark:?} over {over}\n");
            let change = finals.closing.step(changes, passed);
            let change = match change {
                Ok(change) => change,
                Err(e) => {
                    // The list itself is an error in a single run as well.
                    let single = world.single(&built, &world.rows());
                    return match counted(&single) {
                        Err(_) => Ok(()),
                        Ok(_) => Err(format!("ended: {}", e.0)),
                    };
                }
            };
            errors += finals.closing.take_errors().len();
            for row in given_of(change) {
                log += &format!("    -> {}\n", shown(&row));
                *given.entry(format!("{row:?}")).or_insert(0) += 1;
                did.rows += 1;
                did.early += usize::from(!over);
            }
            did.last = finals.closing.kept();
            did.most = did.most.max(did.last);
            let part = &mut did.quarters[(step * 4 / how.steps).min(3)];
            *part = (*part).max(if over { 0 } else { did.last });
            if !how.check {
                continue;
            }

            // What came, and what came with a future of its own.
            let single = world.single(&built, &world.rows());
            let (now, failed) = match counted(&single) {
                Ok(found) => found,
                // A predicate's error is its row's in final rows, by design.
                Err(_) if errors > 0 || !over => {
                    did.errors += 1;
                    continue;
                }
                Err(e) => return Err(format!("the single run is an error, the view is not: {e}")),
            };
            if let Some(row) = less(&given, &now) {
                return Err(format!(
                    "given, and not in a single run now: {row}\n  single {}",
                    shown(&single)
                ));
            }
            if over {
                if now != given {
                    return Err(format!("never given: {:?}", less(&now, &given)));
                }
                if failed != errors {
                    return Err(format!(
                        "{errors} rows left out for errors, a single run has {failed}"
                    ));
                }
                did.errors = failed;
                if finals.closing.late() > 0 {
                    return Err(format!(
                        "{} rows late, though none is",
                        finals.closing.late()
                    ));
                }
                break;
            }
            let all = readings
                .iter()
                .all(|r| r.taken == world.holds[r.of].sent.len());
            if let (Some(mark), Value::List(rows)) = (mark, &single) {
                let t = at(mark);
                let mark = i128::from(t.secs) * 1_000_000_000 + i128::from(t.nanos);
                for row in rows.iter().filter(|row| !has_error(row)) {
                    if claimed(&until, &ty, row).is_some_and(|c| c < mark || c == mark && all)
                        && !given.contains_key(&format!("{row:?}"))
                    {
                        return Err(format!(
                            "its time has passed and it is not given: {}",
                            shown(row)
                        ));
                    }
                }
            }
            for _ in 0..how.futures {
                let mut rows = Vec::new();
                for hold in &world.holds {
                    let mut all = hold.rows.clone();
                    let mut more: Vec<(i64, usize)> = (0..rng.below(4))
                        .map(|_| {
                            let part = rng.below(hold.latest.len());
                            let low = hold.latest[part].map_or(0, |l| l - hold.late);
                            (low + rng.pick(&[0, 0, 1, 2, 5, 10, 20, 40, 80]), part)
                        })
                        .collect();
                    more.sort();
                    for (half, part) in more {
                        let id = rng.below(9) as i64;
                        all[part].push(row(&mut rng, id, half, 0));
                    }
                    rows.push(all);
                }
                let single = world.single(&built, &rows);
                let Ok((future, _)) = counted(&single) else {
                    continue;
                };
                if let Some(row) = less(&given, &future) {
                    return Err(format!("given, and not in a run with rows that can still come: {row}\n  over {:?}\n  single {}",
                        rows.iter().map(|r| r.iter().map(|r| shown(&Value::List(r.clone().into()))).collect::<Vec<_>>()).collect::<Vec<_>>(), shown(&single)));
                }
            }
            if how.load {
                for entry in finals.closing.changes() {
                    match entry.value {
                        Some(value) => saved.insert((entry.node, entry.key), value),
                        None => saved.remove(&(entry.node, entry.key)),
                    };
                }
                (finals, _) = finals_of(&world, &built)?;
                let entries = saved
                    .iter()
                    .map(|((n, k), v)| (n.clone(), k.clone(), v.clone()))
                    .collect();
                finals
                    .closing
                    .load(entries)
                    .map_err(|e| format!("load: {}", e.0))?;
                finals.closing.note_changes();
            }
        }
        Ok(())
    }));
    let result = match result {
        Ok(result) => result,
        Err(e) => {
            let what = e
                .downcast_ref::<String>()
                .cloned()
                .or(e.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(format!("panic: {}", what.unwrap_or_default()))
        }
    };
    result.map(|()| did).map_err(|e| {
        format!(
            "{head}\n{}\n  {e}",
            if std::env::var("NQL_LOG").is_ok() {
                log
            } else {
                String::new()
            }
        )
    })
}

fn finals_of(world: &World, built: &Built) -> std::result::Result<(Finals, Until), String> {
    finals(world, built).map_err(|made| match made {
        Made::Arrival => "refused: arrival".to_string(),
        Made::Refused(why) => format!("refused: {why}"),
    })
}

fn shown(value: &Value) -> String {
    match value {
        Value::Struct(f) => format!("({})", f.iter().map(shown).collect::<Vec<_>>().join(", ")),
        Value::List(f) => format!("[{}]", f.iter().map(shown).collect::<Vec<_>>().join(", ")),
        Value::Int(n) => n.to_string(),
        Value::Timestamp(t) => format!("@{}", (t.secs - START) as f64 + f64::from(t.nanos) / 1e9),
        other => format!("{other:?}"),
    }
}

fn try_all(queries: &[String]) {
    let seeds = setting("NQL_SEEDS", 40);
    let from = setting("NQL_FROM", 1);
    let show = setting("NQL_SHOW", 1200);
    let (mut bad, mut good, mut refused) = (0, 0, 0);
    for query in queries {
        if std::env::var("NQL_SAY").is_ok() {
            println!("at {query}");
        }
        let mut total = Did::default();
        let mut said = false;
        for seed in from..from + seeds {
            let how = How {
                steps: 12,
                futures: setting("FUTURES", 2),
                load: seed % 3 == 0,
                check: true,
            };
            let ran = catch_unwind(AssertUnwindSafe(|| run(query, seed as u64, &how)));
            let ran = ran.unwrap_or_else(|e| {
                let what = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or(e.downcast_ref::<&str>().map(|s| s.to_string()));
                Err(format!("PANIC {query}: {what:?}"))
            });
            match ran {
                Ok(did) => {
                    total.rows += did.rows;
                    total.early += did.early;
                    total.errors += did.errors;
                }
                Err(e) if e.starts_with("refused") || e.starts_with("build") => {
                    if e != "refused: arrival" {
                        if std::env::var("QUIET").is_err() {
                            println!("-- {query}\n     {e}");
                        }
                        refused += 1;
                        said = true;
                        break;
                    }
                }
                Err(e) => {
                    println!("!! {}\n", e.chars().take(show).collect::<String>());
                    bad += 1;
                    said = true;
                    break;
                }
            }
        }
        if !said {
            good += 1;
            if std::env::var("QUIET").is_err() {
                println!(
                    "ok {query}\n     {} rows, {} early, {} errors",
                    total.rows, total.early, total.errors
                );
            }
        }
    }
    println!("{good} good, {bad} bad, {refused} refused");
}

/// A time near the row's own, as a query writes it.
fn near(rng: &mut Rng, t: &str) -> String {
    let by = rng.pick(&[-12, -5, -1, 0, 0, 0, 1, 4, 9]);
    let moved = match by {
        0 => t.to_string(),
        _ if rng.below(3) == 0 => format!("add({t}, \"{by} seconds\")"),
        _ => format!("add_seconds({t}, {by})"),
    };
    match rng.below(8) {
        0 => format!("truncate({moved}, \"{} seconds\")", rng.pick(&[1, 3, 10])),
        1 => format!(
            "add_seconds(truncate({moved}, \"5 seconds\"), {})",
            rng.pick(&[-2, 3])
        ),
        _ => moved,
    }
}

fn found_time(rng: &mut Rng) -> String {
    match rng.below(6) {
        0 => near(rng, "ts"),
        _ => "ts".into(),
    }
}

fn bound(rng: &mut Rng) -> String {
    let up = |rng: &mut Rng| match rng.below(3) {
        0 => format!(
            "{} {} {}",
            near(rng, "t"),
            rng.pick(&[">", ">="]),
            found_time(rng)
        ),
        _ => format!(
            "{} {} {}",
            found_time(rng),
            rng.pick(&["<", "<="]),
            near(rng, "t")
        ),
    };
    let mut all = vec![up(rng)];
    if rng.below(4) > 0 {
        all.push(format!(
            "{} {} add_seconds({}, {})",
            found_time(rng),
            rng.pick(&[">", ">="]),
            near(rng, "t"),
            rng.pick(&[-15, -6, 0])
        ));
    }
    if rng.below(5) == 0 {
        all.push(up(rng));
    }
    if rng.below(3) == 0 {
        let extra = rng.pick(&[
            "v > 0",
            "10 // v > 2",
            "s != \"a\"",
            "(v = 1 or ts <= t)",
            "id != i",
            "f > 0.0",
            "not (v = 2)",
            "has_value(q)",
            "(q ?? 0) = 1",
            "count(lines) > 0",
            "any(lines.ts < t)",
            "ts != t",
            "(ts < t or 10 // v > 3)",
        ]);
        all.insert(rng.below(all.len() + 1), extra.to_string());
    }
    all.join(" and ")
}

/// Rows of another log, or the same, about the row's time.
fn found(rng: &mut Rng, deep: bool) -> String {
    let all = rng.pick(&[
        "pays",
        "pays",
        "pays2",
        "same",
        "payments[k = o]",
        "payments[q = o]",
        "orders[k = o]",
        "items[id = o]",
        "payments[v = o]",
    ]);
    let bound = bound(rng);
    let unbounded = std::env::var("NQL_UNBOUNDED").is_ok();
    let list = match rng.below(12) {
        0 if unbounded => format!("{all}[{bound} and v >= max({all}.v)]"),
        1 => format!("{all}[{bound} and v >= (max({all}[{bound}].v) ?? 0)]"),
        2 => format!("{all}[{bound}][v > 0]"),
        _ => format!("{all}[{bound}]"),
    };
    if deep && list.starts_with("pays") && rng.below(4) == 0 {
        let inner = self::bound(rng);
        return format!("flatten({list}.(goods[{inner}]))");
    }
    list
}

fn over(rng: &mut Rng, list: &str) -> String {
    match rng.below(14) {
        0 => format!("{list}.id"),
        1 => format!("count({list})"),
        2 => format!("sum({list}.v)"),
        3 => format!("sort({list}, by: {{v: desc(v), id}})[:2].id"),
        4 => format!("sort({list}, by: desc(ts))[0].v"),
        5 => format!("({list}[-1]).id"),
        6 => format!("distinct({list}.s)"),
        7 => format!("group({list}, by: {{q}}).{{q, n: count(value), l: value[0].id}}"),
        8 => format!("sum({list}.f)"),
        9 => format!("max({list}.ts)"),
        10 => format!("{list}.(10 // v)"),
        11 => format!("flatten({list}.lines).sku"),
        12 => format!("10 // count({list})"),
        _ => format!("count({list}) % 2"),
    }
}

pub fn generated(rng: &mut Rng) -> String {
    let from = rng.pick(&[
        "orders",
        "orders",
        "orders",
        "orders[v > 0]",
        "orders[has_value(q)]",
    ]);
    let links = "";
    let _ = links;
    let mut fields = vec![
        "t: ts".to_string(),
        "ts".into(),
        "i: id".into(),
        format!("o: {}", rng.pick(&["k", "k", "q", "v"])),
    ];
    let count = rng.below(3) + usize::from(rng.below(6) > 0);
    let mut names = Vec::new();
    for n in 0..count {
        let list = found(rng, true);
        let name = ["x", "y", "z"][n.min(2)].to_string();
        fields.push(format!("{name}: {}", over(rng, &list)));
        names.push(name);
    }
    let mut rows = format!("{from}.{{{}}}", fields.join(", "));
    let whole = |rng: &mut Rng| {
        rng.pick(&["i % 2 = 1", "o != 1", "has_value(o)", "i > 3"])
            .to_string()
    };
    if rng.below(4) == 0 {
        let w = whole(rng);
        rows = format!("({rows})[{w}]");
    }
    let flat = rng.below(7);
    if let (0, Some(_)) = (flat, names.first()) {
        let list = found(rng, false);
        rows = format!("flatten({from}.{{t: ts, ts, i: id, o: k, p: {list}}}.(p.{{t, ts: t, i, o, x: id, u: ts}}))");
        names = vec!["x".into()];
    }
    match rng.below(9) {
        0..=2 => rows,
        3 => {
            let by = rng.pick(&["o", "i", "o, i"]);
            let gap = rng.pick(&[1, 2, 4]);
            let filter = rng.pick(&["", "", "[count(value) > 1]", "[end > start]"]);
            let by = by.replace('o', "k").replace('i', "s");
            format!("flatten(group(orders, by: {{{by}}}).(sessions(value, at: ts, gap: \"{gap} seconds\"){filter}.{{{by}, start, end, n: count(value), a: value.id, m: max(value.v), d: distinct(value.q), g: group(value, by: {{v}}).{{v, n: count(value)}}}}))")
        }
        n => {
            let window = match rng.below(6) {
                0 => "w: ts".to_string(),
                1 => "w: add_seconds(ts, 3)".into(),
                2 => {
                    let (size, every) = (rng.pick(&[2, 5, 10]), rng.pick(&[1, 3, 7]));
                    rows = format!("flatten({rows}.(windows(ts, \"{size} seconds\", \"{every} seconds\").{{w: it, i, o, t{}}}))", names.iter().map(|n| format!(", {n}")).collect::<String>());
                    "w".into()
                }
                _ => format!("w: truncate(ts, \"{} seconds\")", rng.pick(&[1, 5, 10, 20])),
            };
            let key = match (rng.below(4), names.first()) {
                (0, _) => ", o".to_string(),
                (1, Some(x)) => format!(", {x}"),
                _ => String::new(),
            };
            let mut inner = vec![
                format!("w{key}"),
                "n: count(value)".into(),
                "ids: value.i".into(),
            ];
            for name in names.iter().filter(|x| !key.contains(x.as_str())) {
                inner.push(format!("{name}: value.{name}"));
            }
            if rng.below(3) == 0 {
                inner.push("g: group(value, by: {i}).{i, n: count(value)}".into());
            }
            if rng.below(3) == 0 {
                inner.push("l: sort(value, by: {i: desc(i)})[:2].i".into());
            }
            let groups = format!(
                "group({rows}, by: {{{window}{key}}}).{{{}}}",
                inner.join(", ")
            );
            match n {
                4 => format!("({groups})[n > 1]"),
                5 => format!("flatten(({groups}).(ids.{{w, n, j: it}}))"),
                _ => groups,
            }
        }
    }
}

#[test]
fn generated_queries() {
    let mut rng = Rng::new(setting("NQL_GSEED", 1) as u64);
    let queries: Vec<String> = (0..setting("NQL_GEN", 100))
        .map(|_| generated(&mut rng))
        .collect();
    try_all(&queries);
}

/// What a view keeps does not grow, but for a log nothing bounds from below.
#[test]
fn growth() {
    let mut rng = Rng::new(setting("NQL_GSEED", 1) as u64);
    let queries = match std::env::var("NQL_FILE") {
        Ok(_) => listed(),
        Err(_) => (0..setting("NQL_GEN", 100))
            .map(|_| generated(&mut rng))
            .collect(),
    };
    for query in &queries {
        for seed in 1..=setting("NQL_SEEDS", 2) as u64 {
            let how = How {
                steps: 240,
                futures: 0,
                load: false,
                check: false,
            };
            let world = World::new(&["orders", "payments", "items"].map(|name| Kind_ {
                name,
                parts: 1,
                late: 0,
            }));
            let Ok(built) = world.build(query) else { break };
            let Ok((_, until)) = finals_of(&world, &built) else {
                break;
            };
            let open = until.matched.iter().any(|m| m.behind.is_none());
            match run(query, seed, &how) {
                Ok(did) => {
                    let [_, second, _, fourth] = did.quarters;
                    let grew = fourth > second * 3 / 2 + 20;
                    if grew != open {
                        println!(
                            "{} {:?} {query}",
                            if open { "open, still" } else { "GREW" },
                            did.quarters
                        );
                    } else {
                        println!("fine {:?}", did.quarters);
                    }
                }
                Err(e) => println!("!! {}", e.chars().take(300).collect::<String>()),
            }
        }
    }
}

struct StepOf {
    error: bool,
    change: Option<Change>,
}

/// Follows a query whose rows are given as they come, and compares what was
/// given with a single run after every step. The logs are of one partition.
fn arrives(query: &str, seeds: u64) -> std::result::Result<(), String> {
    for seed in 1..=seeds {
        let mut rng = Rng::new(seed);
        let kinds = ["orders", "payments", "items"].map(|name| Kind_ {
            name,
            parts: 1,
            late: 40,
        });
        let mut world = World::new(&kinds);
        let built = world.build(query).map_err(|e| format!("build: {e}"))?;
        let options = ViewOptions {
            whole: false,
            moves: None,
            every_node: false,
        };
        let mut view =
            View::new(&built.plan, built.root, &world.catalog, options).map_err(|e| e.0)?;
        match view.finality() {
            Finality::Arrival => {}
            Finality::Never(never) => return Err(format!("refused: {}", never.why)),
            Finality::Watermark(_) => return Err("refused: by watermarks".into()),
        }
        let ids: Vec<(SourceId, String)> =
            view.sources().map(|s| (s.id, s.name.to_string())).collect();
        let mut given: BTreeMap<String, usize> = BTreeMap::new();
        for step in 0..12 {
            let mut changes = Vec::new();
            for (id, name) in &ids {
                let Some(hold) = world.holds.iter_mut().find(|h| h.name == log_of(name)) else {
                    continue;
                };
                let mut rows = Vec::new();
                for _ in 0..rng.below(4) + usize::from(step == 0) {
                    let new = row(&mut rng, hold.next % 9, hold.next, 0);
                    hold.next += 1;
                    let half = hold.next;
                    rows.extend(hold.take(0, half, new));
                }
                changes.push((
                    *id,
                    SourceChange::Table(TableChange::Append { part: 0, rows }),
                ));
            }
            let stepped = view.step(changes).map_err(|e| e.0)?;
            if stepped.error.is_some() {
                break;
            }
            if let Some(Change::List(list)) = &stepped.change {
                let entries = list.entries().iter();
                if let Some((_, entry)) = entries
                    .clone()
                    .find(|(_, e)| !matches!(e, Entry::Insert { .. }))
                {
                    return Err(format!(
                        "{query}\n  seed {seed} step {step}: a row given changes: {entry:?}"
                    ));
                }
            }
            for row in given_of(stepped.change) {
                *given.entry(format!("{row:?}")).or_insert(0) += 1;
            }
            let (now, _) = counted(&world.single(&built, &world.rows()))?;
            if now != given {
                return Err(format!("{query}\n  seed {seed} step {step}: given and not there {:?}, there and not given {:?}", less(&given, &now), less(&now, &given)));
            }
        }
    }
    Ok(())
}

/// Each query is refused, or its final rows are right.
fn right_or_refused(queries: &[&str]) {
    let mut wrong = Vec::new();
    for query in queries {
        // Of a log of one partition some rows are given as they come.
        let come = catch_unwind(AssertUnwindSafe(|| arrives(query, 40)));
        wrong.extend(
            come.unwrap_or(Ok(()))
                .err()
                .filter(|e| !e.starts_with("refused")),
        );
        for seed in 1..=40 {
            let how = How {
                steps: 12,
                futures: 2,
                load: seed % 3 == 0,
                check: true,
            };
            let ran = catch_unwind(AssertUnwindSafe(|| run(query, seed, &how)));
            let ran = ran.unwrap_or_else(|_| Err(format!("{query}\n  panics")));
            match ran {
                Ok(_) => continue,
                Err(e) if e.starts_with("refused") => {}
                Err(e) => wrong.push(e.chars().take(700).collect()),
            }
            break;
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} are wrong:\n{}",
        wrong.len(),
        queries.len(),
        wrong.join("\n")
    );
}

#[test]
fn a_predicate_that_reads_the_whole_list_of_a_link() {
    right_or_refused(&[
        "orders.{t: ts, x: pays[ts <= t and v >= max(pays.v)].id}",
        "orders.{t: ts, x: pays[ts <= t and count(pays) > 2].id}",
        "orders.{t: ts, x: pays[ts <= t and id = pays[0].id].id}",
        "orders.{t: ts, x: pays[ts <= t and ts >= max(pays.ts)].id}",
    ]);
}

#[test]
fn sessions_of_a_group_read_together() {
    right_or_refused(&[
        r#"flatten(group(orders, by: {k}).{k, s: sessions(value, at: ts, gap: "2 seconds")}.(s.{k, start, end, c: count(s)}))"#,
        r#"flatten(group(orders, by: {k}).{k, s: sessions(value, at: ts, gap: "2 seconds")}.(s.{k, start, end, last: max(s.end)}))"#,
        r#"flatten(group(orders, by: {k}).{k, s: sessions(value, at: ts, gap: "2 seconds").{k, start, end, n: count(value)}}.(s[n = max(s.n)]))"#,
        r#"flatten(group(orders, by: {k}).{k, s: sessions(value, at: ts, gap: "2 seconds")}.(sort(s, by: desc(start))[:1].{k, start, end}))"#,
        r#"flatten(group(orders, by: {k}).{k, s: sessions(value, at: ts, gap: "2 seconds")}.(s.{k, start, end, first: s[0].start}))"#,
        r#"flatten(group(orders, by: {k}).{k, n: names, s: sessions(value, at: ts, gap: "2 seconds")}.(n.{k, id, c: count(s)}))"#,
        r#"flatten(group(orders, by: {k}).{k, s: sessions(value, at: ts, gap: "2 seconds")}.([s[0], s[-1]]))"#,
    ]);
}

#[test]
fn more_than_the_first_of_a_group() {
    right_or_refused(&[
        "group(orders, by: {k}).{k, x: value.lines[0].sku}",
        "group(orders, by: {k}).{k, x: value.(lines[0].sku)}",
        "group(orders.{k, m: names[id = k]}, by: {k}).{k, z: value.m[0].n}",
        "group(group(orders, by: {k, q}), by: {k}).{k, x: value[0]}",
        "group(group(orders, by: {k, q}), by: {k}).{k, x: value[0].value.id}",
    ]);
}

#[test]
fn an_error_for_now_in_a_key() {
    right_or_refused(&[
        r#"group(orders.{ts, t: ts, p: 10 // count(pays[ts <= t])}, by: {w: truncate(ts, "10 seconds"), p}).{w, p, n: count(value)}"#,
        r#"group(orders.{ts, t: ts, p: pays[ts <= t][-1]!.v}, by: {w: truncate(ts, "10 seconds"), p}).{w, p, n: count(value)}"#,
    ]);
}

#[test]
fn a_group_by_nothing() {
    right_or_refused(&["group(orders, by: {}).{n: count(value)}"]);
}

/// The rows given as they come, of the queries of a file.
#[test]
fn arrival() {
    for query in listed() {
        println!("{:?} {query}", arrives(&query, 40));
    }
}

/// The queries of the file `NQL_FILE`.
fn listed() -> Vec<String> {
    let text = std::env::var("NQL_FILE").map(|f| std::fs::read_to_string(f).unwrap());
    let text = text.unwrap_or_default();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

#[test]
fn by_hand() {
    try_all(&match std::env::var("NQL_Q") {
        Ok(query) => vec![query],
        Err(_) => listed(),
    });
}
```
