# Review: the engine's bulk path, analysis, final rows and rewrites

Of `streaming-spike` at e3ad1e9 (found at d4d71e8, run again there). Every finding was seen to happen, by the test named, unless it says
"read, not run". Paths are under `rust/crates/nql/src/`. The tests are one file, `nql/tests/review_engine.rs`, at the end of this one.

In the examples `a` and `b` are logs of rows `struct(id: int, ts: timestamp, v: int, k: int?, d: decimal, …)`, and `s` a table that never
changes. A row is written `(id, seconds, v)`. "Watermark 10" is ten seconds after the start.

| # | Severity | Finding | Test |
| --- | --- | --- | --- |
| 1 | high | Final rows: a log repeated for each row (`a.{id, all: a.id}`) is taken as pointwise. Wrong rows are given as final, or the view dies | `its_own_log_repeated` |
| 2 | high | Final rows: a row exactly at the watermark is dropped as late where the matched rows end at or before it (`ts < t`) | `a_row_at_the_watermark` |
| 3 | high | Final rows: a window whose matched rows end before their row (`ts < add_seconds(t, -60)`) is given that much too early | `a_window_whose_matches_end_before_it` |
| 4 | high | Final rows: the whole list beside a bounded part of it is taken as bounded | `a_list_beside_a_bounded_part_of_it` |
| 5 | high | One row that makes a list an error, then two rows: panic | `rows_after_a_single_one_that_is_an_error` |
| 6 | high | Columns: a batch with rows of several partitions gives groups in another order, with another key and place | `a_batch_of_two_partitions_out_of_order` |
| 7 | high | Final rows: "no other row of this log answers it" ends the view with an internal error | `a_row_that_another_of_its_source_rules_out` |
| 18 | high | `distinct`, `union` and `union_all` of a session's rows panic at the first step (the new rule for `sessions`) | `distinct_of_a_session` |
| 19 | high | Final rows: sessions of sessions, and sessions beside rows of the same log, are accepted, and are wrong or end the view | `sessions_of_sessions`, `groups_of_sessions`, `sessions_beside_rows_of_the_same_log` |
| 22 | high | A match bounded by its row's time (`b[id = o and ts <= t]`) keeps an entry per *pair* of rows: 97,000 for two logs of 800 | `what_is_kept` |
| 8 | medium | Final rows: an error that only holds until the next row ends the view for good | `a_group_that_is_an_error_for_now` |
| 9 | medium | Final rows: a list flattened twice, or a session's rows flattened, ends the view at the first row | `lists_flattened_twice` |
| 10 | medium | Final rows: a window of the time of a matched row of the same log is given too early | `a_window_of_the_time_of_a_matched_row` |
| 11 | medium | A log joined to a table that never changes keeps an entry per row for good, under final windows too | `final_keeps`, `what_is_kept` |
| 12 | medium | Loaded with an error the result does not show, the view takes columns again: panic | `an_error_the_result_does_not_show_after_a_restart` |
| 13 | medium | A view that keeps its whole value panics at the first error beside an aggregate per row | `the_first_error_beside_a_count_per_row` |
| 14 | medium | `explain`: "bounded" for an index of every row; "every element" for a filter that keeps nothing, which also loses its columns | `explained`, `what_is_kept` |
| 20 | medium | A row whose group's list is an error, moved to another group: the error is lost, then a panic | `an_error_that_moves_to_another_group` |
| 15 | low | `min`, `max` over a filter inside a group: another of equal values, written otherwise | `a_filter_inside_a_group_and_equal_decimals` |
| 16 | low | A row in no window counts as late | `a_row_in_no_window` |
| 17 | low | The property test's comparison holds infinity equal to any number | read |
| 21 | low | Final sessions by a key written in two ways (7 and 7.0) end the view when the first closes | `sessions_of_a_key_written_in_two_ways` |

The table is by severity; the sections keep their numbers. Those marked "tried" have the change below.

Findings 1 to 4 and 10 are what `final` promises not to do: a row is given that a single run does not have, without a word.

## 1. A log repeated for each row

**Where:** `maintain/finality.rs:412` (`axes`, the last arm) and `:285` (`shared`).

`shared` says that a node is on the axis its inputs share. A `Lift` of the log `a` over the rows of `a` has two inputs on the same axis, though the
lifted list is *apart* from the row. It was meant to be refused, and is for two different logs. A filter by a key becomes a `Match`, whose bounds are
checked; any other filter, or none, is a `Lift`.

    a.{o: id, all: a.id}
    a + (1, 0, 0)     gives (1, [1])
    a + (2, 10, 0)    gives (2, [2])
    single run        [(1, [1, 2]), (2, [1, 2])]

The same for `a.{o: id, m: a[v > o].id}`, `a.{t: ts, m: a[ts < t].v}`, and where the key of an equality is not one a match takes. Over the rows of a
table that never changes, `s.{o: id, all: a.id}` and `s.{o: id, m: a[v > o].id}` are accepted too: the anchor is then `a`, though the rows
are those of `s`. That dies with "a row came that nothing says the end of", or finds the wait of the row of `a` whose id happens to be the same.

**Fix:** a `Lift` with `zip_depth: 0` is on its donor's axis, and is refused where its producer changes, with the message `shared` has. Tried: the queries
above are refused, and the 5,800 generated queries that are still accepted find no other.

## 2. A row at the watermark

**Where:** `maintain/closing.rs:304` (`anchor_goes`), used at `:347` (`take_in`).

A row at `t` waits for `t + ahead`, where `ahead` is how far past it matched rows may be. The same number says when the row can *go*, and `take_in` drops
as late what could have gone. With `ts < t`, `ahead` is 0: a row whose time is the watermark, which is not late, is dropped. With
`ts < add_seconds(t, -10)` it is -10 s, and every row in the ten seconds after the watermark is.

    a.{o: id, t: ts, n: count(b[id = o and ts < t])}
    a + (1, 10, 0), b + (1, 20, 0)   watermark 10, gives (1, t10, 0)
    a + (2, 10, 0)                   gives nothing, 1 late
    single run                       [(1, t10, 0), (2, t10, 0)]

**Fix:** a row of the anchor goes at `max(at + ahead, at + 1 ns)`; it may still be given at `at + ahead`. Tried.

## 3. A window given before it ends

**Where:** `maintain/closing.rs:260` (`Closing::new`), `:304` and `note_groups`.

A group waits for the end of its window plus `ahead`, and `ahead` may be negative.

    group(a.{o: id, ts, t: ts, m: b[id = o and ts < add_seconds(t, -60)]}, by: {h: truncate(ts, "1 minute")}).{h, n: count(value)}
    a + (1, 5, 0), b + (1, 5, 0)     watermark 5, gives (t0, 1)
    a + (2, 10, 0)                   1 late
    single run                       [(t0, 2)]

**Fix:** `ahead` is at least 0 where the rows are groups. `max(0)` everywhere, with the fix of 2, is simplest. Tried.

## 4. The whole list beside a bounded part of it

**Where:** `maintain/finality.rs:517` (`matches`). The comment there says that every reader but the filters sees all rows of a key; nothing checks that there is none.

    a.{o: id, t: ts, all: b[id = o], near: all[ts < add_seconds(t, 5)]}.{o, n: count(all), m: count(near)}
    a + (1, 0, 0), b + (1, 1, 0)     
    a + (2, 10, 0), b + (2, 11, 0)   gives (1, 1, 1)
    b + (1, 12, 0)
    single run                       [(1, 2, 1), (2, 1, 1)]

**Fix:** take the bounds only where the match cannot be reached from the root but through that filter. Tried, as a walk from the root that stops at the filter.

## 5. A single row that is an error

**Where:** `maintain/view.rs:540` (`run_columns`, `Err(changes)`), `maintain/bulk.rs:411`.

A step of one row is walked. Where that row makes a list an error (a filter's predicate that fails), the view goes on with `bulk` set, and the next step
of two rows is taken as columns on top of it. `run_columns` gives up `bulk` where the columns hold an error, and `load` does for a result that is one; this way in is not closed.

    a[10 // v != 3].id                sum(a[10 // v != 3].v)
    a + (1, 0, 1), (2, 0, 2)
    a + (3, 0, 0)                     both: an error, as in a single run
    a + (4, 0, 1), (5, 0, 2)          panics: "the second change follows the first: … a list change of a non-list",
                                      or "a row that was inserted"

It is what any log does that has one bad line and then some good ones. The property test takes steps of one row, but few with an error, and two seeds.

**Fix:** after a walked step, `bulk = None` where a node taken per row was set to an error value (`made[node]` is `Set(Error)`). Tried. See also 12.

## 6. A batch of several partitions

**Where:** `maintain/bulk.rs:602` (`keep`: `group.places[0]`) and `evaluate`, which takes a group's key from the first row *to come*.

A group's place is its first member's, and its key is written as that member writes it. In a batch the rows are in the order they came, and those of partition 1 can be before
those of partition 0. The first of each group is then not the first by place.

    group(a, by: {v}).{v, n: count(value)}            two partitions, one step
    a[1] + v 7,  a[0] + v 8,  a[0] + v 7
    given        [(7, 2), (8, 1)]  and with a key of decimals [(1.0, 3)]
    single run   [(8, 1), (7, 2)]                             [(1, 3)]

Final rows have the key wrong as well (`group(a, by: {h: truncate(ts, "20 seconds"), d})`).

**Fix:** sort what came by place where the plan has groups, which costs nothing for one partition (`is_sorted`). Tried. `gives_rows` can stay in the order of arrival.

## 7. Rows that another row of the same log rules out

**Where:** `maintain/closing.rs:510` (`follow`, "a row not given yet changed").

With one log on both sides, a row stays as long as it can be *found*, which may be longer than it can *look*. When what it found has gone, its value changes. If it was given, that is
expected; if a filter had left it out, it now comes into the result, and the view ends.

    (a.{o: id, t: ts, n: count(a[v = o and ts > add_seconds(t, -20) and ts < add_seconds(t, 20)])})[n = 0].o
    a + (1, 20, 5)
    a + (5, 35, 1)
    a + (6, 65, 0)    "final rows: a row not given yet changed as rows that nothing needs left"
    single run        [6, 7]

"Every request without a response" over one log is this query.

**Fix:** while rows leave, an entry whose wait has passed (or is no longer kept) is decided: drop it from `rows` and go on. Tried.

## 8. An error for now

**Where:** `maintain/closing.rs:590` (`advance`: "an error that is no one row's").

    (group(a, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value)})[1 // (n - 1) > 0].n
    a + (1, 0, 1)     n is 1: "division by zero", and the view has ended
    a + (2, 5, 1)     n is 2
    single run        [2, 2]

A view that is not final reports the error and goes on when it goes. For final rows, an error is only one when the rows it is of are final.

**Fix:** keep the change waiting as `View::given` does, and give the error only where the row it is of is final, or the logs have ended. Not tried.

## 9. Lists flattened twice

**Where:** `maintain/closing.rs:483` (`wait`), which looks one level into an id; `maintain/finality.rs:698`, which accepts any `Flatten` over sessions.

    flatten(flatten(group(a, by: {h: truncate(ts, "1 minute")}).(value.{id, x: xs.{x: it}})).x)
    flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "10 seconds").value.{id, v}))

Both are accepted and end at the first row: "final rows: a row came that nothing says the end of as rows that nothing needs left".

**Fix:** look into the first part of the id until one waits; for sessions, whose wait is under `(group, session)`, try the first two parts of a longer tuple. Tried: both then give the
single run's rows.

## 10. A window of a matched row's time

**Where:** `maintain/finality.rs:337` (`window`), which does not look at `time.matched`.

    group(flatten(a.{o: v, t: ts, m: a[id = o and ts <= t and ts > add_seconds(t, -100)]}.m), by: {h: truncate(ts, "10 seconds")}).{h, n: count(value)}
    a + (1, 0, 1)
    a + (2, 20, 1)    gives (t0, 2)
    a + (3, 40, 1)    "final rows: a row given already changed"
    single run        [(t0, 3)]

The time is that of the row found, up to 100 s before the row that found it.

**Fix:** refuse where `time.matched` (tried), or add `behind` to the wait.

## 11. A log joined to what never changes

**Where:** `maintain/rules/matched.rs` (`keep`, `note_donor`; `needs` and `settle` have no case for a target that is still).

The donors are kept by key so that a change of the target finds them. A target that never changes finds none, and they are kept all the same:
`a.{o: id, w: s[id = o].d}`, a stream with a lookup in a file, keeps 189 entries after 187 rows and 799 after 797. `explain` does say "grows with the input".

Under final rows a group is forgotten by its key (`View::forget`), and a source's rows without a change (`forget_rows`), so nothing removes these: 
`group(a.{o: id, ts, m: s[id = o].v}, by: {h: truncate(ts, "20 seconds")}).{h, n: sum(value.(count(m)))}` keeps 200 entries after 80 steps and 709 after 320, as does the
same through a link. That is what "drops what was kept for them" says does not happen.

**Fix:** where neither the target nor its keys change, keep no donors and no keyless ones, as the page says of the other side.

## 12. An error the result does not show, after a restart

**Where:** `maintain/save.rs:261` (`load`), which gives up columns only where the *result* is an error.

    count(group(a, by: {}).{x: any(value[10 // v != 3].(v = 1))})
    a + (1, 0, 0)     1, as in a single run; the row of the group holds an error that `count` does not read
    saved and loaded
    a + (2, 0, 2)     panics: "a row that was inserted"

**Fix:** save that columns were given up, as an entry beside `result.errors`. Giving them up where a node that `Bulk` takes per row has kept an error (`rule.kept().entries > 0`) was tried: it ends the panics, but
counts a cast's failures under `::?` too, which columns can follow, and `ordered_queries` then sees other ids inside rows after a restart.

## 13. The first error of a view that keeps its value

**Where:** `maintain/walk.rs:150` (`reset`) and `maintain/rules/range.rs:361` (`update`).

Where a list becomes an error, both build its whole value from *before* the step, to see whether anything changed. `needs` does not say so, and an aggregate per row that is `idle` has dropped its state.

    group(a[(10 // v) > 1], by: {id}).{id, n: sum(value[count(xs) = 1].v)}     asked for its whole value
    a + (1, 0, 2)
    a + (2, 0, 1), (3, 0, 0)     panics: "a row that was inserted", where a single run is an error

Of 2,500 generated queries over one log a handful do it without the whole value too.

**Fix:** ask only whether it was a null or an error (`look.absent`), not what it was; in `range`, give the error as `Failures::updated` does. Tried, both.

## 14. What `explain` says

**Where:** `maintain/explain.rs:106` (`growth`), `maintain/rules/range.rs` (`keeping`).

- `s.{o: id, n: count(a[id = o])}` is said to be bounded: `growth` looks at the match's donor only. It keeps an entry per row of `a` (799 after 797).
  **Fix:** the worse of the donor and the target.
- `a[v > 1]` is said to keep "every element, by the value compared", growing with the input. Its bound never changes, so it keeps nothing, and measured it does. `Bulk::find` (`bulk.rs:332`)
  believes the same answer, so a filter by `<`, `<=`, `>` or `>=` with a number written in the query is walked, row by row; `a[k > 0]` with a `k` that can be null is not.
  **Fix:** `keeping` is None where `fixed`.

## 15. `max` over a filter inside a group

**Where:** `maintain/bulk.rs:613`. The rows that the filter kept are handed on with the places of the first rows of the group, as many as there are. Among equal values the first by place is the one given, so
with several partitions another may be: `group(a, by: {v}).{v, m: max(value[id != 0].d)}` gives 1.0 where a single run gives 1. The result is only written otherwise.

**Fix:** carry the places through filters of a group, as `evaluate` does for the rows; or take no columns there.

## 16. A row in no window

**Where:** `maintain/closing.rs:348`. With windows further apart than they are long (`windows(ts, "10 seconds", "1 minute")`), a row between two of them can go before it comes, and is counted as left out. The rows given are right.

## 17. What the property test cannot see

- `approximately` (`maintain/check.rs:127`) holds infinity equal to any number: the difference is infinite, and so is the tolerance. Any error is equal to any other, and a decimal to one of another scale.
- `MODES` gives all sources one kind of change. A log beside a table, a clock or a bound that changes is not tried, nor two partitions in one step (`Table::change` has `part: 0`).
- The feeds of `fed.rs` have no event time, and `final.rs` compares after the logs end: it does not look at what was given early. Its bounds are `>= t`, `< t + n`, never before `t`.

## 18. `distinct` of a session

**Where:** `maintain/rules/sessions.rs` (`stands`, `members_between`, `within`); it shows in `maintain/rules/distinct.rs:68` (`unsided`).

    sessions(a, at: ts, gap: "5 seconds").{start, x: distinct(value.v)}
    a + (1, 0, 1), (2, 1, 1)       panics: "a side"; a single run gives [(t0, [1])]

A member's place is given as `time.join(place)`: two components. A place is to be one (STREAMING_ENGINE.md, section 1), and `distinct`, `union` and `union_all` put a side before it and take it off again.

**Fix:** the order's table may have the two; what the rule tells others is `Key::tuple(&[time, place])`. Tried: `members_between` and `within` do it.

## 19. Sessions with more around them

**Where:** `maintain/finality.rs` (`sessions`, `sessions_at`). It finds the first node of sessions and checks what reads its group. It does not look for a second one above it, nor for the same log read apart:
only *other* sources that change are refused.

    flatten(group(flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end})), by: {v})
      .(sessions(value, at: end, gap: "15 seconds").{v, start, end, n: count(value)}))
    flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end}))
      .{o: v, t: start, near: a[id = o and ts < add_seconds(t, 60)].id}

Both end with "a row not given yet changed" or "nothing says the end of"; a single run gives rows.

**Fix:** refuse a second node of sessions that changes, a `Match` whose target changes, and a `Lift` with `zip_depth: 0` whose producer does. Tried.

The walk from the root also stops at the first `Flatten`, whichever it is, so that groups of sessions flattened again are accepted, and end at the first row (`groups_of_sessions`):
`flatten(group(flatten(… sessions …), by: {v}).{x: value}.x)`. The one it stops at must be the one over the sessions. Not tried.

A row inside a session also waits longer when the session does. `step` drops a row from the queue when its wait has changed, and `note_sessions` puts back only the session's own row: with 9 fixed, a row of
`….value.{id, v}` is then never given. Put it back with its new wait (tried).

## 20. An error that moves to another group

**Where:** `maintain/rules/flatten.rs` (`follow`). For each entry it drops the old error and then keeps the new one. Other rules drop all old ones first, since places are taken over. Here a group that comes is met before the
one that goes, both at the place of their one row.

    flatten(group(u, by: {v}).(value[10 // id > 1].{id}))          u: a table with a key
    u + (0, 0, 2)               an error, as in a single run
    u ~ (0, 0, 1)               the same error; the rule keeps none now
    u + (4, 0, 3)               panics: "a list change of a non-list"

**Fix:** go through the changes twice, first for what was and then for what is. Tried.

## 21. Sessions of a key written in two ways

**Where:** `maintain/rules/group.rs` (`key`), under `closed_rows`. The groups of sessions stay open while their closed rows leave. A group's key is written as its first member has it, and that leaves.

    flatten(group(a, by: {d}).(sessions(value, at: ts, gap: "5 seconds").{d, start, n: count(value)}))
    a with d = 7.0 at 0, 7 at 3, 7 at 30, 7 at 50
    single run    [(7.0, t0, 2), (7.0, t30, 1), (7.0, t50, 1)]
    view          "final rows: a row not given yet changed as rows that nothing needs left"

**Fix:** keep the key of the first member there ever was, as `compact` groups do (`keys`), for the group whose sessions are closed.

## 22. An entry per pair of rows

**Where:** `maintain/rules/range.rs` (`settle`: `self.fixed = !inputs[2].changes()`).

A filter by `<` and the like orders its elements only where the bound can move. The bound here is a field of the row, `t`; rows of `a` come, so its *list* changes, and the rule takes the bound to move. The
bound of a row that is there never does.

    a.{o: id, t: ts, m: b[id = o and ts <= t].v}       two logs of ids 0 to 6
    202 and 191 rows     5,512 entries in the filter, 786 elsewhere
    833 and 813 rows     96,747 entries in the filter, 3,292 elsewhere

This is the rate before a payment, the page's own example of what is kept for good. The rows would be; this is their product, and `--final` has it as well while a row is open.

**Fix:** `fixed = !inputs[2].stirs(self.depth)`. Tried: the filter keeps nothing, and 1,500 generated queries hold.

## Smaller things

- `a.{o: id, t: ts, m: b[id = o and ts = t]}` is refused as unbounded, though `ts = t` is the tightest bound there is: both equalities go into the match, and only a filter over it is looked at for bounds. So is `truncate(add_seconds(ts, 5), "20 seconds")` as a window. Both refusals are safe.
- `final` with a bound on one side only (`ts < t + 10`) keeps the other log for good (`Matched::behind`: "for ever"), as it must. Nothing in the messages says so.
- `Closing::kept` leaves out `members`, the rows of open sessions.

## What held up

With the trial changes below, on e3ad1e9 or d4d71e8:

- **Mixed kinds of change.** 21,000 generated queries over a log of one partition and one of two, a table with a key, a clock, a bound that changes and a table that does not, each with 10 to 12 seeds of eight steps, a third of the runs saved
  and loaded at every step: some two million steps, compared strictly (order, a decimal's digits, the sign of zero, infinity). Nulls, NaN, `-0.0`, text with a zero byte and empty lists are in the values. Nothing was left but the findings above. The analysis did not once say "never moves" or "never goes" of
  something that did, but for errors (13).
- **Columns.** 7,500 queries over one log with 30 seeds: steps of 0, 1, 2, 3 and 12 rows in one view, by columns and walked. About 1,000 of each 2,500 are taken as columns.
- **Final rows.** Some 5,800 accepted queries, of 14,500 generated, with two logs of different lateness and partitions, one of them silent in a third of the runs, rows at bounds and at the watermark, `windows` with `truncate`, sessions that join, null keys, saved and loaded at every step: each row once, equal to the single run's,
  and over half of them before the end.
- **Sessions** as kept by their new rule: joins, splits, equal times, times made of a bound that changes, errors that come and go, inside groups and links, 200 seeds each, and 4,000 generated queries with one step in four of sessions, but for 18 and 20.
- **Rewrites in a single run.** `lifted_out`, `matches`, both, and `push_down` after `lifted_out`, on 1,600 queries and 20 sets of data each: 130,000 runs, the same value, written the same, and no error gained or lost.
- **State.** From 80 steps to 320, what final views keep grew only under 11 and 22, and where a match has no bound from below, for all of `FINAL` and 100 generated queries. What `explain` calls bounded was, for 240 queries, but for 14.
- With the trial changes the crate's own tests that touch this pass, but for `ordered_queries` (see 12).

## Not covered

`links_as_matches` with more than one key field, or beyond one hop, in final rows. `recurse` beside logs beyond two queries. Optional lists that are null as a whole beside logs. `idle` and `max_ahead` with final rows. Windows of months, daylight saving, and event times with
fractions of a second. `why.rs`. Views of more than a few hundred rows, and speed. The rewrites' errors over nested lists that are null.

## The trial changes

Made to see past each finding; they are not proposals of code. The one in `save.rs` breaks `ordered_queries`, and the one in `bulk.rs` for 15 only takes no columns. 8, 11, 14, 16, 17 and 21 have none.

```diff
diff --git a/rust/crates/nql/src/maintain/bulk.rs b/rust/crates/nql/src/maintain/bulk.rs
index 6e44b09..39ce44a 100644
--- a/rust/crates/nql/src/maintain/bulk.rs
+++ b/rust/crates/nql/src/maintain/bulk.rs
@@ -29,7 +29,7 @@ pub(super) struct Appending {
     fixed: Vec<NodeId>,
     /// The nodes that give for the new rows their part of what they give for
     /// all, in order.
-    rows: Vec<NodeId>,
+    pub rows: Vec<NodeId>,
     /// The aggregates of the whole list.
     pub folds: Vec<NodeId>,
     pub groups: Vec<AppendingGroup>,
@@ -41,7 +41,7 @@ pub(super) struct Appending {
 pub(super) struct AppendingGroup {
     pub node: NodeId,
     /// The nodes made of each group's rows, in order.
-    nodes: Vec<NodeId>,
+    pub nodes: Vec<NodeId>,
     /// The aggregates of each group's rows.
     pub aggregates: Vec<NodeId>,
     /// The reads of `value`, the groups' lists of rows.
@@ -315,6 +315,17 @@ impl Bulk {
         }
         let appending = classify(plan, root, order, &drivers)?;
 
+        // TRIAL: a filter inside a group loses its rows' places.
+        for group in &appending.groups {
+            let filters = group.nodes.iter().any(|&n| matches!(plan.kind(n), NodeKind::Filter { .. }));
+            let picks = group.aggregates.iter().any(|&n| {
+                matches!(plan.kind(n), NodeKind::Aggregate { signature, .. }
+                    if matches!(signature.declared_by.name(), "min" | "max"))
+            });
+            if filters && picks {
+                return None;
+            }
+        }
         // What is computed per row: nothing that reads a target or a link, as
         // each batch would read it whole.
         let per_row = appending.rows.iter().chain(&appending.fixed);
@@ -440,6 +451,12 @@ impl Bulk {
                 _ => {}
             }
         }
+        // TRIAL: a group's first row is that of the least place.
+        if !self.plan.groups.is_empty() && !came.places.is_sorted() {
+            let mut pairs: Vec<(Key, Value)> = came.places.into_iter().zip(came.rows).collect();
+            pairs.sort_by(|a, b| a.0.cmp(&b.0));
+            (came.places, came.rows) = pairs.into_iter().unzip();
+        }
         Ok(came)
     }
 
diff --git a/rust/crates/nql/src/maintain/closing.rs b/rust/crates/nql/src/maintain/closing.rs
index 13c8d9d..57c004e 100644
--- a/rust/crates/nql/src/maintain/closing.rs
+++ b/rust/crates/nql/src/maintain/closing.rs
@@ -257,7 +257,7 @@ impl Closing {
         }
         Closing {
             view,
-            ahead: ahead.unwrap_or(0),
+            ahead: ahead.unwrap_or(0).max(0),
             until,
             timed,
             waiting: Waiting::default(),
@@ -301,7 +301,7 @@ impl Closing {
         let after = |end: i128| end.saturating_add(self.ahead);
         match self.until.groups {
             None if self.until.matched.is_empty() => ALWAYS,
-            None => after(at),
+            None => after(at).max(at.saturating_add(1)),
             Some((_, _, span, _)) => after(match span {
                 Span::Instant => at.saturating_add(1),
                 Span::Truncated(length) => end(nanos(timestamp(at).floor(length)), length),
@@ -480,7 +480,20 @@ impl Closing {
     /// as a row of a flattened list is.
     fn wait(&self, id: &Key) -> Option<i128> {
         let of = |id: &Key| waiting(&self.waiting.waits.get(When::After, id)?);
-        of(id).or_else(|| of(id.untuple()?.first()?))
+        // TRIAL: at any depth of flattening.
+        let mut id = id.clone();
+        loop {
+            if let Some(wait) = of(&id) {
+                return Some(wait);
+            }
+            let parts = id.untuple()?;
+            if let Some(session) = parts.get(..2) {
+                if let Some(wait) = of(&Key::tuple(session)) {
+                    return Some(wait);
+                }
+            }
+            id = parts.into_iter().next()?;
+        }
     }
 
     /// Keeps the result, and notes the rows that are new. While rows are taken
@@ -503,6 +516,12 @@ impl Closing {
                         rows.remove(id);
                         continue;
                     }
+                    // TRIAL: what is left out of the result is decided too.
+                    let over = self.wait(id).is_none_or(|wait| wait <= self.passed);
+                    if leaving && over && !is_given(id) {
+                        rows.remove(id);
+                        continue;
+                    }
                     // A row may take another place as its group's first
                     // member goes: it is the same row.
                     let moved = matches!(entry, Entry::Update { change: None, .. });
@@ -624,6 +643,11 @@ impl Closing {
             let (wait, _, id) = self.queue.pop_first().expect("a row that waits");
             // It may wait longer by now.
             if self.wait(&id) != Some(wait) {
+                // TRIAL: a row of a session waits as long as that does.
+                let again = self.wait(&id).filter(|later| *later > wait);
+                if let (Some(later), Some((place, _))) = (again, self.waiting.rows.get(When::After, &id)) {
+                    self.queue.insert((later, place, id));
+                }
                 continue;
             }
             // It may be gone again, or given already.
diff --git a/rust/crates/nql/src/maintain/finality.rs b/rust/crates/nql/src/maintain/finality.rs
index 23bdebd..3528428 100644
--- a/rust/crates/nql/src/maintain/finality.rs
+++ b/rust/crates/nql/src/maintain/finality.rs
@@ -334,7 +334,7 @@ impl Analysis<'_> {
         };
         for (_, field) in fields {
             match self.read(*field) {
-                Some(Read::Time(time)) if time.source == source => {
+                Some(Read::Time(time)) if time.source == source && !time.matched => {
                     return Ok(Axis::Groups(source, node));
                 }
                 Some(Read::Again(function)) => {
@@ -409,6 +409,18 @@ impl Analysis<'_> {
                     }
                     found
                 }
+                // TRIAL: a list repeated for each row is read apart from it.
+                NodeKind::Lift { producer, zip_depth: 0, .. } if axes[producer.index()].is_some() => {
+                    let (Some(Axis::Rows(source)) | Some(Axis::Groups(source, _))) = axes[producer.index()] else {
+                        unreachable!()
+                    };
+                    let why = format!(
+                        "this reads '{}' apart from the rows of the result, so that what comes \
+                         later changes rows already given",
+                        self.name(source)
+                    );
+                    return Err(Never { why, node: *producer });
+                }
                 _ => self.shared(&axes, &inputs)?,
             };
         }
@@ -514,8 +526,19 @@ impl Analysis<'_> {
                 ahead: 0,
             };
             let mut ahead = None;
-            if let [(_, predicate)] = filters[..] {
-                ahead = self.bounds(predicate, anchor, &mut matched);
+            if let [(filter, predicate)] = filters[..] {
+                // TRIAL: nothing else reads the match.
+                let mut seen = BTreeSet::new();
+                let mut open = vec![self.view.root];
+                while let Some(next) = open.pop() {
+                    if next == filter || !seen.insert(next) {
+                        continue;
+                    }
+                    open.extend(slots(self.plan.kind(next)).iter().map(|slot| slot.child));
+                }
+                if !seen.contains(&node) {
+                    ahead = self.bounds(predicate, anchor, &mut matched);
+                }
             }
             let Some(ahead) = ahead else {
                 let time = self.event_time(anchor).map_or("ts", |(field, _)| field);
@@ -681,6 +704,20 @@ impl Analysis<'_> {
                 "sessions beside another source that changes are not final here",
             );
         }
+        // TRIAL: one node of sessions, and nothing that reads the log apart.
+        for &other in &self.view.order {
+            let apart = match self.plan.kind(other) {
+                NodeKind::Apply { operation: Operation::Sessions { .. }, .. } => {
+                    other != node && self.changes(other)
+                }
+                NodeKind::Match { target, .. } => self.changes(*target),
+                NodeKind::Lift { producer, zip_depth: 0, .. } => self.changes(*producer),
+                _ => false,
+            };
+            if apart {
+                return refuse(other, "this reads the log apart from the sessions");
+            }
+        }
         let time = self.plain(times);
         if !time.is_some_and(|t| t.source == anchor && t.offset == 0) {
             return refuse(
diff --git a/rust/crates/nql/src/maintain/rules/flatten.rs b/rust/crates/nql/src/maintain/rules/flatten.rs
index 4619627..cf5572b 100644
--- a/rust/crates/nql/src/maintain/rules/flatten.rs
+++ b/rust/crates/nql/src/maintain/rules/flatten.rs
@@ -127,6 +127,7 @@ impl Flatten {
         change: &Change,
         look: &Look,
         touched: &mut Vec<Key>,
+        pass: When,
     ) {
         let Change::List(list) = change else {
             panic!("a list changed as {change:?}");
@@ -139,9 +140,9 @@ impl Flatten {
                 Entry::Update {
                     place: None,
                     change: Some(change @ Change::List(_)),
-                } if !leaf => self.follow(row, ids, change, look, touched),
+                } if !leaf => self.follow(row, ids, change, look, touched, pass),
                 _ => {
-                    for when in [When::Before, When::After] {
+                    for when in [pass] {
                         let Some(places) = self.places(row, ids, look, when) else {
                             continue;
                         };
@@ -296,7 +297,10 @@ impl Rule for Flatten {
         let before = self.first_error(at, When::Before);
         let mut touched = Vec::new();
         if let Some(change) = changes[0] {
-            self.follow(at.row, &mut Vec::new(), change, look, &mut touched);
+            // TRIAL: every old error goes before a new one is kept.
+            for pass in [When::Before, When::After] {
+                self.follow(at.row, &mut Vec::new(), change, look, &mut touched, pass);
+            }
         }
         match (before, self.first_error(at, When::After)) {
             (before, Some(error)) => Updated::Change(
diff --git a/rust/crates/nql/src/maintain/rules/range.rs b/rust/crates/nql/src/maintain/rules/range.rs
index 87aab48..c7cd2a4 100644
--- a/rust/crates/nql/src/maintain/rules/range.rs
+++ b/rust/crates/nql/src/maintain/rules/range.rs
@@ -232,7 +232,8 @@ impl Rule for Range {
     }
 
     fn settle(&mut self, inputs: &[&Motion], _needed: bool) {
-        self.fixed = !inputs[2].changes();
+        // TRIAL: the bound of a row that is there.
+        self.fixed = !inputs[2].stirs(self.depth);
     }
 
     fn kept(&self) -> Kept {
@@ -358,7 +359,12 @@ impl Rule for Range {
         }
 
         let after = self.error(at, look, When::After);
-        if before.is_some() || after.is_some() {
+        // TRIAL: without building what was there.
+        if let Some(error) = after {
+            let change = (before.as_ref() != Some(&error)).then(|| Change::Set(Held::Value(error)));
+            return Updated::Change(change);
+        }
+        if before.is_some() {
             return Updated::compared(self, at, look);
         }
         if changes[2].is_some() {
diff --git a/rust/crates/nql/src/maintain/rules/sessions.rs b/rust/crates/nql/src/maintain/rules/sessions.rs
index 9b8e978..ebc182b 100644
--- a/rust/crates/nql/src/maintain/rules/sessions.rs
+++ b/rust/crates/nql/src/maintain/rules/sessions.rs
@@ -153,7 +153,11 @@ impl Sessions {
         let last = row.join(last).after_all();
         let entries = self.order.between(when, &first, &last).into_iter();
         entries
-            .map(|(key, (id, _))| (id, key.strip_prefix(&row).expect("under the row")))
+            // TRIAL: a place is one component.
+            .map(|(key, (id, _))| {
+                let stands = key.strip_prefix(&row).expect("under the row");
+                (id, Key::tuple(&stands.components()))
+            })
             .collect()
     }
 
@@ -353,7 +357,7 @@ impl Sessions {
         let session = self.session(at, start, when)?;
         let (time, stands) = self.stands(at, id, look, when)?;
         let inside = *start <= time && time <= session.end;
-        inside.then_some(stands)
+        inside.then(|| Key::tuple(&stands.components()))
     }
 }
 
diff --git a/rust/crates/nql/src/maintain/save.rs b/rust/crates/nql/src/maintain/save.rs
index a301c9c..7cc3824 100644
--- a/rust/crates/nql/src/maintain/save.rs
+++ b/rust/crates/nql/src/maintain/save.rs
@@ -262,6 +262,14 @@ impl View {
         if self.is_error() || self.pending.is_some() {
             self.without_bulk();
         }
+        // TRIAL: nor on top of an error that the result does not show.
+        let hidden = self.bulk.as_ref().is_some_and(|bulk| {
+            let mut nodes = bulk.plan.rows.iter().chain(bulk.plan.groups.iter().flat_map(|g| &g.nodes));
+            nodes.any(|&node| self.order.contains(&node) && self.rules.get(node).kept().entries > 0)
+        });
+        if hidden {
+            self.without_bulk();
+        }
         self.steps = 1;
         Ok(())
     }
diff --git a/rust/crates/nql/src/maintain/view.rs b/rust/crates/nql/src/maintain/view.rs
index 6868f4e..49e2063 100644
--- a/rust/crates/nql/src/maintain/view.rs
+++ b/rust/crates/nql/src/maintain/view.rs
@@ -161,7 +161,7 @@ pub struct View {
     watched: Vec<NodeId>,
     pub(super) reads: Reads,
     /// How rows that only come are taken without a walk, where they can be.
-    bulk: Option<Bulk>,
+    pub(super) bulk: Option<Bulk>,
     /// Whether rows that come to the result are given as rows.
     as_rows: bool,
     /// Those of the step that is being made.
@@ -768,6 +768,17 @@ impl View {
             return Err(error);
         }
         drop(look);
+        // TRIAL: no columns on top of a list that a walked row made an error.
+        let failed = self.bulk.as_ref().is_some_and(|bulk| {
+            let error = |node: &NodeId| {
+                let change = made[node.index()].as_ref();
+                matches!(change, Some(Change::Set(Held::Value(Value::Error(_)))))
+            };
+            bulk.plan.rows.iter().any(error)
+        });
+        if failed {
+            self.bulk = None;
+        }
         // The result's change is the caller's alone, so that it is freed when
         // they are done with it and not in the next step.
         let root = match self.options.every_node {
diff --git a/rust/crates/nql/src/maintain/walk.rs b/rust/crates/nql/src/maintain/walk.rs
index c81e1da..6e10a8c 100644
--- a/rust/crates/nql/src/maintain/walk.rs
+++ b/rust/crates/nql/src/maintain/walk.rs
@@ -146,9 +146,10 @@ impl Walk<'_, '_> {
         self.remove(path);
         let value = self.insert(path);
         // A null or an error that stays is no change.
-        if absence(&value).is_some() {
-            let before = self.look.get(self.node, &way(path), When::Before);
-            if before == value {
+        // TRIAL: without building what was there.
+        if let Some(now) = absence(&value) {
+            let before = self.look.absent(self.node, &way(path), When::Before);
+            if before.is_some_and(|before| Held::Value(before) == Held::Value(now)) {
                 return None;
             }
         }
```

## The tests and the generator

`crates/nql/tests/review_engine.rs`. The tests named in the table fail at e3ad1e9 (`final_keeps`, `explained` and `what_is_kept` print). `Gen` makes the queries; `World` holds the sources, one `Kind_` each. The change to the generator the engine's own tests need most is this: a kind of
change per source, several partitions in a step, more steps of one bad row, and a strict comparison.

```sh
cargo test -p nql --test review_engine -- a_row its_own            # by hand
NQL_GEN=3000 NQL_SEEDS=10 cargo test -p nql --test review_engine mixed_generated -- --nocapture
NQL_GEN=3000 NQL_SEEDS=12 cargo test -p nql --test review_engine final_generated -- --nocapture
NQL_SESSIONS=3 …                    # one step in three is of sessions
NQL_ONE='a[v > 1]' NQL_SEEDS=500 cargo test -p nql --test review_engine one_query -- --nocapture
NQL_KEEPS='a[v > 1];s.{o: id, n: count(a[id = o])}' cargo test -p nql --test review_engine what_is_kept -- --nocapture
```

`NQL_GEN_SEED` chooses the queries, `NQL_FROM` the first seed, `NQL_SHRINK` how many seeds are tried for a short failure, and `NQL_SOFT` prints without failing. `CARGO_PROFILE_DEV_OPT_LEVEL=1` makes a run about ten times as fast.

```rust
//! A review of the engine: views over sources that change in different ways at
//! once, taken in steps of any size, saved and loaded; and final rows given by
//! hand-made watermarks.
//!
//! `NQL_SEEDS`, `NQL_FROM`, `NQL_GEN` and `NQL_QUERY` widen or narrow a run.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::{apply, Change, Entry, Held, Key as Id};
use nql::exec::Executor;
use nql::maintain::{
    approximately, Closing, Finality, Passed, SourceChange, SourceId, View, ViewOptions,
};
use nql::package::prelude::*;
use nql::package::Facts;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::types::decimal::Decimal;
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
        (self.0 % n.max(1) as u64) as usize
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub fn pick<'t, T>(&mut self, items: &'t [T]) -> &'t T {
        &items[self.below(items.len())]
    }
}

fn setting(name: &str, default: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.and_then(|v| v.parse().ok()).unwrap_or(default)
}

// --- The sources ----------------------------------------------------------------

/// How a source changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind_ {
    /// Rows come in this many partitions; the lateness, in seconds.
    Log {
        parts: i64,
        late: i64,
    },
    /// Rows of a key come, change and go.
    Table,
    /// One value that is replaced.
    Value,
    Still,
}

#[derive(Clone)]
struct Told(
    &'static str,
    Kind_,
    Arc<dyn Log>,
    Arc<Mutex<Vec<(i64, Vec<Value>)>>>,
);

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
        // Each partition by itself, as facts judge lateness in it.
        let parts = self.3.lock().unwrap().clone().into_iter();
        let batches = parts.map(|(part, rows)| Ok(Batch::of_partition(part, rows)));
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }
    fn describe(&self, _: &Request) -> String {
        "by hand".into()
    }
    fn arrives(&self) -> bool {
        matches!(self.1, Kind_::Log { .. })
    }
    fn feed(&self) -> Option<Feed> {
        let feed = |names, grows, appends| Feed {
            log: self.2.clone(),
            table: self.0.to_string(),
            names,
            grows,
            appends,
        };
        match self.1 {
            Kind_::Log { parts, .. } => Some(feed(Names::Given, parts == 1, parts > 1)),
            Kind_::Table => Some(feed(Names::Fields(vec!["id".into()]), false, false)),
            Kind_::Value => Some(feed(Names::Given, false, false)),
            Kind_::Still => None,
        }
    }
}

fn int() -> NqlType {
    primitive(&PrimitiveType::new("int"))
}
fn text() -> NqlType {
    primitive(&PrimitiveType::new("text"))
}
fn named(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

/// `struct(id: int, ts: timestamp, v: int, k: int?, d: decimal, f: float,
/// s: text, xs: list(int))`.
fn row_type() -> NqlType {
    NqlType::structure(row_fields(), false)
}

fn row_fields() -> Vec<FieldDef> {
    vec![
        field("id", int()),
        field("ts", named("timestamp")),
        field("v", int()),
        field("k", optional(int())),
        field("d", named("decimal")),
        field("f", named("float")),
        field("tx", text()),
        field("xs", list(int())),
    ]
}

const START: i64 = 1_700_000_040;

fn at(secs: i64) -> Timestamp {
    Timestamp {
        secs: START + secs,
        nanos: 0,
    }
}

fn decimal(coefficient: i128, scale: u32) -> Value {
    Value::Decimal(Decimal::from_parts(coefficient, scale).unwrap())
}

/// A row of the time `secs`.
fn row(rng: &mut Rng, id: i64, secs: i64) -> Value {
    let v = *rng.pick(&[0, 1, 1, 2, 2, 3, 5]);
    let k = match rng.below(4) {
        0 => Value::Null,
        _ => Value::Int(rng.below(3) as i64),
    };
    let d = rng.pick(&[
        (10, 1),
        (100, 2),
        (1, 0),
        (25, 1),
        (250, 2),
        (0, 0),
        (0, 2),
        (-1, 0),
    ]);
    let f = *rng.pick(&[0.0, -0.0, 1.5, f64::NAN, 2.0, f64::INFINITY, -1.0]);
    let s = *rng.pick(&["a", "a\0", "a\0b", "", "b", "1", "2", "\0"]);
    let xs = (0..rng.below(4)).map(|_| Value::Int(rng.below(4) as i64));
    Value::Struct(vec![
        Value::Int(id),
        Value::Timestamp(at(secs)),
        Value::Int(v),
        k,
        decimal(d.0, d.1),
        Value::Float(f),
        Value::Text(s.into()),
        Value::List(xs.collect()),
    ])
}

fn time_of(row: &Value) -> i64 {
    match row {
        Value::Struct(fields) => match fields[1] {
            Value::Timestamp(t) => t.secs - START,
            _ => panic!("no time"),
        },
        _ => panic!("no row"),
    }
}

/// One source as the test holds it.
pub struct Holding {
    pub name: &'static str,
    pub kind: Kind_,
    ty: NqlType,
    /// A log's or a table's rows by id.
    rows: BTreeMap<Id, Value>,
    value: Value,
    /// Per partition, its next offset and its latest time.
    offsets: Vec<(usize, Option<i64>)>,
    next_id: i64,
    part_of: BTreeMap<Id, i64>,
    /// What a reader gives, of a source that stays as it is.
    read: Arc<Mutex<Vec<(i64, Vec<Value>)>>>,
}

impl Holding {
    fn new(name: &'static str, kind: Kind_) -> Holding {
        let ty = match kind {
            Kind_::Value => match name {
                "now" => named("timestamp"),
                _ => int(),
            },
            _ => list(row_type()),
        };
        let parts = match kind {
            Kind_::Log { parts, .. } => parts,
            _ => 0,
        };
        Holding {
            name,
            kind,
            ty,
            rows: BTreeMap::new(),
            value: Value::Null,
            offsets: vec![(0, None); parts as usize],
            next_id: 0,
            part_of: BTreeMap::new(),
            read: Arc::default(),
        }
    }

    fn by_partition(&self) -> Vec<(i64, Vec<Value>)> {
        let mut parts: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for (id, row) in &self.rows {
            let part = self.part_of.get(id).copied().unwrap_or(0);
            parts.entry(part).or_default().push(row.clone());
        }
        parts.into_iter().collect()
    }

    fn now(&self) -> Value {
        match self.kind {
            Kind_::Value => self.value.clone(),
            _ => Value::List(self.rows.values().cloned().collect()),
        }
    }

    /// The rows of `sent`, each of a partition, that are not late, as a change.
    pub fn append(&mut self, sent: Vec<(usize, Value)>) -> Vec<TableChange> {
        let Kind_::Log { late, parts } = self.kind else {
            panic!("rows of no log");
        };
        let mut out: Vec<TableChange> = Vec::new();
        for (part, row) in sent {
            let (offset, latest) = &mut self.offsets[part];
            *offset += 1;
            let time = time_of(&row);
            if latest.is_some_and(|latest| time < latest - late) {
                continue;
            }
            *latest = (*latest).max(Some(time));
            let id = match parts {
                1 => Id::index(*offset),
                _ => Id::tuple(&[Id::index(part), Id::index(*offset)]),
            };
            self.rows.insert(id.clone(), row.clone());
            self.part_of.insert(id.clone(), part as i64);
            match out.last_mut() {
                Some(TableChange::Append { part: last, rows }) if *last == part as i64 => {
                    rows.push((id, row));
                }
                _ => out.push(TableChange::Append {
                    part: part as i64,
                    rows: vec![(id, row)],
                }),
            }
        }
        out
    }

    fn watermark(&self) -> Option<i64> {
        let Kind_::Log { late, .. } = self.kind else {
            return Some(i64::MAX);
        };
        let least = self.offsets.iter().map(|(_, latest)| *latest);
        least.min().flatten().map(|latest| latest - late)
    }

    /// Something that happens to it; empty: nothing.
    fn change(&mut self, rng: &mut Rng, clock: i64) -> Vec<SourceChange> {
        let table = |changes: Vec<TableChange>| {
            let changes = changes.into_iter();
            changes.map(SourceChange::Table).collect::<Vec<_>>()
        };
        match self.kind {
            Kind_::Still => Vec::new(),
            Kind_::Log { parts, .. } => {
                let count = *rng.pick(&[0, 1, 1, 2, 3, 3, 12]);
                let sent = (0..count).map(|_| {
                    self.next_id += 1;
                    let time = clock - (rng.below(5) * rng.below(5)) as i64 * 5;
                    let part = rng.below(parts as usize);
                    (part, row(rng, self.next_id % 7, time))
                });
                let sent = sent.collect();
                table(self.append(sent))
            }
            Kind_::Value => {
                self.value = match self.name {
                    "now" => Value::Timestamp(at(clock)),
                    _ => Value::Int(rng.below(6) as i64),
                };
                let set = Change::Set(Held::Value(self.value.clone()));
                table(vec![TableChange::Change(set)])
            }
            Kind_::Table => {
                let mut changes = Vec::new();
                for _ in 0..1 + rng.below(3) {
                    let id = rng.below(5) as i64;
                    let key = Id::of_value(&Value::Int(id));
                    let new = row(rng, id, clock);
                    match (self.rows.get(&key).cloned(), rng.below(3)) {
                        (None, _) => {
                            self.rows.insert(key, new.clone());
                            changes.push(RowChange::Insert(new));
                        }
                        (Some(old), 0) => {
                            self.rows.remove(&key);
                            changes.push(RowChange::Delete(old));
                        }
                        (Some(old), _) => {
                            self.rows.insert(key, new.clone());
                            changes.push(RowChange::Update {
                                before: Some(old),
                                after: new,
                                unchanged: Vec::new(),
                            });
                        }
                    }
                }
                table(vec![TableChange::Rows(changes)])
            }
        }
    }
}

pub struct World {
    pub catalog: SchemaCatalog,
    pub holds: Vec<Holding>,
}

impl World {
    pub fn new(kinds: &[(&'static str, Kind_)]) -> World {
        let mut catalog = SchemaCatalog::new();
        let mut holds = Vec::new();
        let records: BTreeMap<&str, nql::package::Record> = kinds
            .iter()
            .map(|(name, _)| (*name, record(&format!("row of {name}"), row_fields())))
            .collect();
        let mut sources: BTreeMap<&str, Source> = BTreeMap::new();
        for &(name, kind) in kinds {
            let mut hold = Holding::new(name, kind);
            if kind != Kind_::Value {
                hold.ty = list(records[name].ty());
            }
            let log: Arc<dyn Log> = Arc::new(NoLog);
            let mut source = Source::new(hold.ty.clone(), Told(name, kind, log, hold.read.clone()));
            if let Kind_::Log { late, .. } = kind {
                let mut options = Options::new()
                    .with("event_time", "ts")
                    .with("lateness", format!("{late}s"));
                source = Facts::take(&mut options).unwrap().apply(source).unwrap();
            }
            sources.insert(name, source.clone());
            catalog.register_source(name, source);
            holds.push(hold);
        }
        // Links between the log and the table, and to what stays.
        for (from, link, to, many, on) in [
            ("a", "who", "u", false, ("id", "id")),
            ("a", "same", "s", false, ("id", "id")),
            ("u", "clicks", "a", true, ("id", "v")),
            ("a", "b_rows", "b", true, ("id", "id")),
        ] {
            let (Some(record), Some(source)) = (records.get(from), sources.get(to)) else {
                continue;
            };
            let ty = match many {
                true => source.ty.clone(),
                false => optional(records[to].ty()),
            };
            record.relate(link, ty, source, &[on]);
        }
        World { catalog, holds }
    }

    fn values(&self) -> SchemaCatalog {
        let mut catalog = self.catalog.clone();
        for hold in &self.holds {
            catalog.register(hold.name, hold.ty.clone(), hold.now());
        }
        catalog
    }

    pub fn build(&self, query: &str) -> std::result::Result<Built, String> {
        let ast = nql::syntax::parser::parse(query).map_err(|e| e.message)?;
        let functions = nql::stdlib::function_catalog();
        let types = nql::stdlib::types::type_catalog();
        Builder::new(&self.catalog, &functions, &types)
            .build(&ast)
            .map_err(|e| e.message)
    }

    fn single(&self, built: &Built) -> std::result::Result<Value, String> {
        for hold in &self.holds {
            *hold.read.lock().unwrap() = hold.by_partition();
        }
        let catalog = self.values();
        let result = Executor::new(&catalog).execute(&built.plan, built.root);
        result.map_err(|e| e.0)
    }

    fn starts(&mut self, rng: &mut Rng) {
        for hold in &mut self.holds {
            match hold.kind {
                Kind_::Value => {
                    hold.change(rng, 0);
                }
                Kind_::Still | Kind_::Table => {
                    for id in 0..rng.below(5) as i64 {
                        let key = Id::of_value(&Value::Int(id));
                        let new = row(rng, id, 0);
                        hold.rows.insert(key, new);
                    }
                    *hold.read.lock().unwrap() = hold.by_partition();
                }
                Kind_::Log { .. } => {}
            }
        }
    }
}

/// The same value, written the same: a decimal's scale and a zero's sign too.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Decimal(a), Value::Decimal(b)) => {
            (a.coefficient(), a.scale()) == (b.coefficient(), b.scale())
        }
        (Value::Float(x), Value::Float(y)) => {
            let finite = x.is_finite() && y.is_finite();
            let same = finite && approximately(a, b) || x == y || x.is_nan() && y.is_nan();
            same && (*x != 0.0 || x.to_bits() == y.to_bits())
        }
        (Value::Struct(a), Value::Struct(b)) | (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => approximately(a, b),
    }
}

/// Plain text of a value.
fn shown(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) => format!("{x:?}"),
        Value::Bool(b) => b.to_string(),
        Value::Decimal(d) => format!("{}e-{}", d.coefficient(), d.scale()),
        Value::Text(t) => format!("{t:?}"),
        Value::Timestamp(t) => format!("t{}", t.secs - START),
        Value::Struct(fields) => {
            let fields: Vec<String> = fields.iter().map(shown).collect();
            format!("({})", fields.join(", "))
        }
        Value::List(items) => {
            let items: Vec<String> = items.iter().map(shown).collect();
            format!("[{}]", items.join(", "))
        }
        other => format!("{other:?}"),
    }
}

fn shown_changes(changes: &[(String, SourceChange)]) -> String {
    let mut out = String::new();
    for (name, change) in changes {
        match change {
            SourceChange::Table(TableChange::Append { part, rows }) => {
                for (_, row) in rows {
                    out += &format!("    {name}[{part}] + {}\n", shown(row));
                }
            }
            SourceChange::Table(TableChange::Change(Change::Set(value))) => {
                out += &format!("    {name} := {}\n", shown(&value.to_value()));
            }
            SourceChange::Table(TableChange::Rows(rows)) => {
                for row in rows {
                    out += &match row {
                        RowChange::Insert(row) => format!("    {name} + {}\n", shown(row)),
                        RowChange::Delete(row) => format!("    {name} - {}\n", shown(row)),
                        RowChange::Update { after, .. } => {
                            format!("    {name} ~ {}\n", shown(after))
                        }
                        other => format!("    {name} {other:?}\n"),
                    };
                }
            }
            SourceChange::Value(value) => {
                out += &format!("    {name} = {}\n", shown(&value.to_value()));
            }
            other => out += &format!("    {name} {other:?}\n"),
        }
    }
    out
}

fn guarded(
    run: impl FnOnce() -> std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => result,
        Err(panic) => {
            let message = panic.downcast_ref::<String>().cloned();
            let message = message.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(format!("panic: {}", message.unwrap_or_default()))
        }
    }
}

// --- Kept current -----------------------------------------------------------------

/// The name the test knows a source by, which one read through a link has not.
fn name_of(source: &nql::maintain::SourceInfo<'_>) -> String {
    match source.feed {
        Some(feed) => feed.table.clone(),
        None if source.name == "same" => "s".into(),
        None => source.name.to_string(),
    }
}

static STEPS: AtomicUsize = AtomicUsize::new(0);
static ERRORS: AtomicUsize = AtomicUsize::new(0);

type Saved = BTreeMap<(String, Vec<u8>), Vec<u8>>;

fn save(saved: &mut Saved, entries: Vec<nql::maintain::Entry>) {
    for entry in entries {
        let at = (entry.node, entry.key);
        match entry.value {
            Some(value) => saved.insert(at, value),
            None => saved.remove(&at),
        };
    }
}

fn stored(saved: &Saved) -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let entries = saved.iter();
    entries
        .map(|((node, key), value)| (node.clone(), key.clone(), value.clone()))
        .collect()
}

/// `query` over sources of these kinds, through random steps; `load`: made anew
/// from its save after every step.
pub fn current(
    kinds: &[(&'static str, Kind_)],
    query: &str,
    seed: u64,
    steps: usize,
    load: bool,
) -> std::result::Result<bool, String> {
    let mut rng = Rng::new(seed);
    let mut world = World::new(kinds);
    let built = world.build(query)?;
    let options = ViewOptions {
        whole: rng.one_in(4),
        moves: None,
        every_node: false,
    };
    let mut log = String::new();
    let mut bulk = false;
    let result = guarded(|| {
        let new = || View::new(&built.plan, built.root, &world.catalog, options);
        let mut view = new().map_err(|e| e.0)?;
        bulk = view.takes_columns();
        let as_rows = !options.whole
            && seed % 5 == 4
            && view.rows_only_come()
            && !built.plan.ty(built.root).optional;
        if as_rows {
            view.give_rows();
        }
        view.note_changes();
        let mut passed_on: Vec<Value> = Vec::new();
        let sources: Vec<(SourceId, String)> =
            view.sources().map(|s| (s.id, name_of(&s))).collect();
        let catalog = world.catalog.clone();
        let mut saved = Saved::new();
        let mut result = Held::Value(Value::Null);
        let mut clock = 0;
        world.starts(&mut rng);
        for step in 0..=steps {
            clock += rng.below(5) as i64 * 5;
            let mut changes: Vec<(SourceId, SourceChange)> = Vec::new();
            for (id, name) in &sources {
                let hold = world.holds.iter_mut().find(|h| h.name == name).unwrap();
                if step == 0 {
                    let first = match hold.kind {
                        Kind_::Log { .. } => {
                            let none = TableChange::Append {
                                part: 0,
                                rows: Vec::new(),
                            };
                            let mut first = vec![SourceChange::Table(none)];
                            if rng.one_in(2) {
                                first.extend(hold.change(&mut rng, clock));
                            }
                            first
                        }
                        Kind_::Table => {
                            let rows = hold.rows.values().cloned().map(RowChange::Insert);
                            vec![SourceChange::Table(TableChange::Rows(rows.collect()))]
                        }
                        Kind_::Value | Kind_::Still => {
                            vec![SourceChange::Value(Held::new(hold.now(), &hold.ty))]
                        }
                    };
                    changes.extend(first.into_iter().map(|change| (*id, change)));
                    continue;
                }
                if rng.one_in(3) && sources.len() > 1 {
                    continue;
                }
                let change = hold.change(&mut rng, clock);
                changes.extend(change.into_iter().map(|change| (*id, change)));
            }
            let named: Vec<(String, SourceChange)> = changes
                .iter()
                .map(|(id, c)| {
                    (
                        sources.iter().find(|s| s.0 == *id).unwrap().1.clone(),
                        c.clone(),
                    )
                })
                .collect();
            log += &format!("  step {step}\n{}", shown_changes(&named));
            STEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let expected = world.single(&built);
            let given = view.step(changes).map_err(|e| e.0)?;
            if as_rows {
                passed_on.extend(given.rows.clone());
                match &given.change {
                    Some(Change::Set(Held::List(rows))) => {
                        passed_on.extend(rows.values().map(Held::to_value));
                    }
                    Some(Change::List(list)) => {
                        for (_, entry) in list.entries() {
                            let Entry::Insert { value, .. } = entry else {
                                return Err("a row that only comes changed".into());
                            };
                            passed_on.push(value.to_value());
                        }
                    }
                    None => {}
                    Some(other) => return Err(format!("not rows: {other:?}")),
                }
                match (&expected, &given.error) {
                    (Ok(expected), None) => accounted(&passed_on, expected, true)?,
                    (Err(_), Some(_)) => break,
                    _ => return Err(format!("{expected:?} but {:?}", given.error)),
                }
                if load {
                    save(&mut saved, view.changes());
                    view =
                        View::new(&built.plan, built.root, &catalog, options).map_err(|e| e.0)?;
                    view.load(stored(&saved)).map_err(|e| e.0)?;
                    view.give_rows();
                    view.note_changes();
                }
                continue;
            }
            if let Some(change) = &given.change {
                result = apply(&result, change).map_err(|e| format!("{e}\nchange {change:?}"))?;
            }
            match (&expected, &given.error) {
                (Ok(expected), None) if same(&result.to_value(), expected) => {}
                (Err(_), Some(_)) => {
                    ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                _ => {
                    return Err(format!(
                        "  single {}\n  view   {} {:?}",
                        expected.map_or_else(|e| format!("error {e}"), |v| shown(&v)),
                        shown(&result.to_value()),
                        given.error
                    ))
                }
            }
            if load {
                save(&mut saved, view.changes());
                view = View::new(&built.plan, built.root, &catalog, options).map_err(|e| e.0)?;
                view.load(stored(&saved)).map_err(|e| e.0)?;
                view.note_changes();
            }
        }
        Ok(())
    });
    result.map(|()| bulk).map_err(|e| {
        format!("query {query}\nseed {seed} load {load} bulk {bulk} {options:?}\n{log}{e}")
    })
}

// --- Final rows -------------------------------------------------------------------

/// What a run of final rows did.
#[derive(Default, Debug, Clone, Copy)]
pub struct Did {
    pub rows: usize,
    pub early: usize,
    pub most: usize,
    pub late: u64,
}

/// Rows given as final, by one step after another.
pub struct Finals {
    closing: Closing,
    sources: Vec<(SourceId, String)>,
    given: Vec<Value>,
    errors: usize,
}

impl Finals {
    pub fn new(world: &World, built: &Built) -> std::result::Result<Option<Finals>, String> {
        let options = ViewOptions {
            whole: false,
            moves: None,
            every_node: false,
        };
        let view = View::new(&built.plan, built.root, &world.catalog, options).map_err(|e| e.0)?;
        match view.finality() {
            Finality::Never(never) => Err(format!("refused: {}", never.why)),
            Finality::Arrival => Ok(None),
            Finality::Watermark(until) => {
                let closing = View::closing(&built.plan, built.root, &world.catalog, until);
                let mut closing = closing.map_err(|e| e.0)?;
                closing.note_changes();
                let sources = closing.sources().map(|s| (s.id, name_of(&s))).collect();
                Ok(Some(Finals {
                    closing,
                    sources,
                    given: Vec::new(),
                    errors: 0,
                }))
            }
        }
    }

    pub fn step(
        &mut self,
        changes: Vec<(String, TableChange)>,
        passed: Passed,
    ) -> std::result::Result<Vec<Value>, String> {
        let changes = changes.into_iter().filter_map(|(name, change)| {
            let found = self.sources.iter().find(|(_, other)| *other == name)?;
            Some((found.0, SourceChange::Table(change)))
        });
        let changes = changes.collect();
        let change = self.closing.step(changes, passed).map_err(|e| e.0)?;
        self.errors += self.closing.take_errors().len();
        let new: Vec<Value> = match change {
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
        };
        self.given.extend(new.clone());
        Ok(new)
    }
}

fn passed(world: &World, read: &[(SourceId, String)]) -> Passed {
    let logs = world
        .holds
        .iter()
        .filter(|h| read.iter().any(|(_, name)| *name == h.name));
    let logs = logs.filter(|h| matches!(h.kind, Kind_::Log { .. }));
    let marks: Vec<Option<i64>> = logs.map(Holding::watermark).collect();
    match marks.into_iter().min().flatten() {
        Some(time) => Passed::Time(at(time)),
        None => Passed::Nothing,
    }
}

/// Every row given is one of the single run's, each once, none missing at the
/// end.
fn accounted(given: &[Value], single: &Value, over: bool) -> std::result::Result<(), String> {
    let Value::List(rows) = single else {
        return Err(format!("not rows: {}", shown(single)));
    };
    let mut left: Vec<&Value> = rows.iter().collect();
    for row in given {
        match left.iter().position(|other| same(row, other)) {
            Some(found) => {
                left.remove(found);
            }
            None => {
                return Err(format!(
                    "  given {}\n  single {}",
                    shown(row),
                    shown(single)
                ))
            }
        }
    }
    match over && !left.is_empty() {
        true => Err(format!(
            "  never given {}",
            shown(&Value::List(left.into_iter().cloned().collect()))
        )),
        false => Ok(()),
    }
}

pub fn finals(
    kinds: &[(&'static str, Kind_)],
    query: &str,
    seed: u64,
    steps: usize,
    load: bool,
) -> std::result::Result<Did, String> {
    let mut rng = Rng::new(seed);
    let mut world = World::new(kinds);
    let built = world.build(query)?;
    let Some(mut finals) = Finals::new(&world, &built)? else {
        return Err("refused: arrival".into());
    };
    let mut log = String::new();
    let mut did = Did::default();
    let result = guarded(|| {
        let mut saved = Saved::new();
        let mut clock = 0;
        world.starts(&mut rng);
        // One source may be slow, or say nothing at all.
        let quiet = rng.below(6);
        let mut each = Vec::new();
        for step in 0..=steps {
            clock += rng.below(6) as i64 * 5;
            let mut changes: Vec<(String, TableChange)> = Vec::new();
            if step == 0 {
                for hold in world.holds.iter().filter(|h| h.kind != Kind_::Still) {
                    let none = Vec::new();
                    changes.push((
                        hold.name.into(),
                        TableChange::Append {
                            part: 0,
                            rows: none,
                        },
                    ));
                }
            }
            for (at, hold) in world.holds.iter_mut().enumerate() {
                if quiet == at || rng.one_in(3) {
                    continue;
                }
                for change in hold.change(&mut rng, clock) {
                    if let SourceChange::Table(change) = change {
                        changes.push((hold.name.into(), change));
                    }
                }
            }
            let over = step == steps;
            let passed = match over {
                true => Passed::Everything,
                false => passed(&world, &finals.sources),
            };
            let named: Vec<(String, SourceChange)> = changes
                .iter()
                .map(|(name, c)| (name.clone(), SourceChange::Table(c.clone())))
                .collect();
            let mark = match passed {
                Passed::Time(t) => format!("t{}", t.secs - START),
                other => format!("{other:?}"),
            };
            log += &format!("  step {step}, watermark {mark}\n{}", shown_changes(&named));
            let new = finals.step(changes, passed)?;
            each.push(new.len());
            for row in &new {
                log += &format!("    -> {}\n", shown(row));
            }
            did.most = did.most.max(finals.closing.kept());
            if !over {
                did.early += new.len();
            }
            if load {
                save(&mut saved, finals.closing.changes());
                let given = std::mem::take(&mut finals.given);
                let errors = finals.errors;
                finals = Finals::new(&world, &built)?.unwrap();
                finals.closing.load(stored(&saved)).map_err(|e| e.0)?;
                finals.closing.note_changes();
                (finals.given, finals.errors) = (given, errors);
            }
        }
        did.rows = finals.given.len();
        did.late = finals.closing.late();
        let single = world.single(&built);
        match single {
            Ok(single) => accounted(&finals.given, &single, finals.errors == 0)?,
            Err(_) if finals.errors > 0 => {}
            Err(error) => return Err(format!("the single run is an error: {error}")),
        }
        if did.late > 0 {
            return Err(format!("{} rows late, though none is", did.late));
        }
        Ok(())
    });
    // The list itself is an error in a single run too.
    let result = match result {
        Err(_) if world.single(&built).is_err() => Ok(()),
        result => result,
    };
    result
        .map(|()| did)
        .map_err(|e| format!("query {query}\nseed {seed} load {load} kinds {kinds:?}\n{log}{e}"))
}

fn report(failures: Vec<String>) {
    let show = setting("NQL_SHOW", 1500) as usize;
    for failure in &failures {
        let first: String = failure.chars().take(show).collect();
        println!("--- {first}\n");
    }
    println!("{} fail", failures.len());
    if std::env::var("NQL_SOFT").is_err() {
        assert!(failures.is_empty());
    }
}

const FINAL: &[&str] = &[
    r#"group(a.{o: id, ts, m: s[id = o].v}, by: {h: truncate(ts, "20 seconds")}).{h, n: sum(value.(count(m)))}"#,
    r#"group(a.{ts, m: same.v}, by: {h: truncate(ts, "20 seconds"), m}).{h, m, n: count(value)}"#,
    r#"group(a, by: {h: ts::date}).{h, n: count(value)}"#,
    r#"group(a, by: {h: date(ts)}).{h, n: count(value)}"#,
    r#"group(a, by: {h: truncate(ts, "week"), v}).{h, v, n: count(value)}"#,
    r#"group(a, by: {h: truncate(ts, "10 seconds"), t: ts}).{h, t, n: count(value)}"#,
    r#"group(a.{ts, w: same.v}, by: {h: truncate(ts, "10 seconds"), w}).{h, w, n: count(value)}"#,
    r#"group(flatten(a.{o: id, t: ts, m: b[id = o and ts <= add_seconds(t, 10)], w: windows(ts, "30 seconds", "10 seconds")}.(w.{w: it, n: count(m)})), by: {w}).{w, n: sum(value.n)}"#,
    r#"group(flatten(a.{o: id, t: ts, m: b[id = o and ts <= add_seconds(t, 10) and ts > add_seconds(t, -20)], w: windows(ts, "30 seconds", "10 seconds")}.(w.{w: it, m})), by: {w}).{w, n: count(flatten(value.m))}"#,
    "a.{o: id, t: ts, m: b_rows[ts <= add_seconds(t, 10)].v}",
    "a.{o: id, w: same.v}",
    r#"flatten(group(a.{ts, v, w: same.v}, by: {w}).(sessions(value, at: ts, gap: "10 seconds").{w, start, end, n: count(value)}))"#,
    r#"flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "10 seconds").{v, start, d: max(value.d), top: sort(value, by: {d: desc(d)})[:1].id}))"#,
    r#"flatten(group(a, by: {}).(sessions(value, at: ts, gap: "3 seconds").{start, end, n: count(value)}))"#,
    r#"flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "10 seconds").value.{id, v}))"#,
    "a[v > 1].{id, ts}",
    r#"group(a, by: {h: truncate(ts, "20 seconds"), tx}).{h, tx, n: count(value), d: min(value.d), e: max(value.d)}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds"), k}).{h, k, n: count(value), ids: value.id}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds"), f}).{h, f, n: count(value)}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds"), d}).{h, d, n: count(value)}"#,
    // Bounds that end before the row's own time.
    "a.{o: id, t: ts, m: b[id = o and ts < add_seconds(t, -10)].v}",
    "a.{o: id, t: ts, m: b[id = o and ts < t].v}",
    "a.{o: id, t: ts, m: b[id = o and ts <= t].v}",
    "a.{o: id, t: ts, m: b[id = o and ts < t and ts > add_seconds(t, -20)].v}",
    "a.{o: id, t: ts, m: b[id = o and ts < add_seconds(t, -10) and ts > add_seconds(t, -30)].v}",
    "a.{o: id, t: ts, m: b[id = o and ts > add_seconds(t, 10) and ts < add_seconds(t, 20)].v}",
    "a.{o: id, t: ts, m: b[id = o and ts = t].v}",
    r#"group(a.{o: id, ts, t: ts, m: b[id = o and ts < add_seconds(t, -10)]}, by: {h: truncate(ts, "20 seconds")}).{h, n: sum(value.(count(m)))}"#,
    // The list of all matches beside a bounded one.
    "a.{o: id, t: ts, all: b[id = o], near: all[ts < t]}.{o, n: count(all), m: count(near)}",
    "a.{o: id, t: ts, all: b[id = o], near: all[ts < add_seconds(t, 20)]}.{o, n: count(all), m: count(near)}",
    "a.{o: id, t: ts, all: b[id = o]}.{o, n: count(all), m: count(all[ts < t])}",
    // Its own source.
    "a.{o: id, t: ts, m: a[id = o and ts < t].v}",
    "a.{o: id, t: ts, m: a[id = o and ts <= t and ts >= add_seconds(t, -20)].v}",
    "a.{o: id, t: ts, m: a[ts < t].v}",
    "a.{o: id, all: a.id}",
    "a.{o: id, m: a[v > o].id}",
    "s.{o: id, m: a[v > o].id}",
    "s.{o: id, m: a[id = o].id}",
    "s.{o: id, all: a.id}",
    "(s.{o: id, m: a[v > o].id})[count(m) > 1].o",
    "s.{o: id, m: a[v > o].{id, d}}.m[0].id",
    "a.{o: id, m: b.id}",
    "a.{o: id, m: b[v > o].id}",
    "a.{o: id, t: ts, m: b[ts > add_seconds(t, -10) and ts < add_seconds(t, 10)].id}",
    "a.{o: id, t: ts, m: b[id = o and ts <= add_seconds(t, 10)][0].v}",
    "a.{o: id, t: ts, k, m: b[(k = o) ?? false and ts <= add_seconds(t, 10)].v}",
    "a.{o: k, t: ts, m: b[(k = o) ?? false and ts <= add_seconds(t, 10) and v > 1].v}",
    "a.{o: id, t: ts, m: b[id = o and ts <= add_seconds(t, 10)].{id, ts}, n: b[id = o and ts <= add_seconds(t, 25) and ts > t].v}",
    "a.{o: id, t: ts, m: b[id = o and ts <= add_seconds(t, 10)].{id, ts}, n: a[id = o and ts <= add_seconds(t, 25) and ts > t].v}",
    "a.{o: id, t: ts, m: b[id = o and add_seconds(ts, 10) <= t and add_seconds(ts, 20) >= t].v}",
    "a.{o: id, t: ts, m: b[id = o and add_seconds(t, 10) > ts and add_seconds(t, -20) <= ts].v}",
    "a.{o: id, t: ts, m: b[id = o and (ts <= t or v > 1) and ts <= add_seconds(t, 20)].v}",
    "a.{o: id, t: ts, m: b[id = o and not (ts > t)].v}",
    r#"a.{o: id, t: truncate(ts, "20 seconds"), m: b[id = o and ts < t].v}"#,
    r#"group(a.{o: id, ts, t: ts, m: b[id = o and ts < add_seconds(t, 30)]}, by: {h: truncate(ts, "20 seconds")}).{h, n: sum(value.(count(m)))}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value), m: b[ts < add_seconds(h, 20) and ts >= h].id}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value), m: count(b[ts = h])}"#,
    r#"group(flatten(a.{u: id, t: ts, m: a[id = u and ts < add_seconds(t, 20) and ts > add_seconds(t, -40)]}.m), by: {h: truncate(ts, "20 seconds")}).{h, n: count(value)}"#,
    r#"group(flatten(a.{u: id, t: ts, m: b[id = u and ts < add_seconds(t, 20) and ts > add_seconds(t, -40)]}.m), by: {h: truncate(ts, "20 seconds")}).{h, n: count(value)}"#,
    "flatten(a.{u: id, t: ts, m: b[id = u and ts < add_seconds(t, 20)]}.m).id",
    // Windows.
    r#"group(flatten(a.(windows(ts, "30 seconds", "10 seconds").{w: it, v: v})), by: {w}).{w, n: count(value)}"#,
    r#"group(flatten(a.(windows(ts, "10 seconds", "30 seconds").{w: it, v: v})), by: {w}).{w, n: count(value)}"#,
    r#"group(flatten(a.{ts, w: windows(ts, "30 seconds", "10 seconds")}.(w.{w: it, h: truncate(ts, "20 seconds")})), by: {w, h}).{w, h, n: count(value)}"#,
    r#"group(a.{h: truncate(ts, "20 seconds"), g: truncate(ts, "1 minute"), v}, by: {g, h}).{g, h, n: count(value)}"#,
    r#"group(a.{h: truncate(ts, "20 seconds"), ts, v}, by: {h, m: hour(ts)}).{h, m, n: count(value)}"#,
    r#"group(a, by: {h: truncate(add_seconds(ts, 5), "20 seconds")}).{h, n: count(value)}"#,
    r#"group(a, by: {h: add_seconds(ts, 5), v}).{h, v, n: count(value)}"#,
    r#"group(a, by: {h: add_seconds(ts, -5), v}).{h, v, n: count(value)}"#,
    // Lists of lists.
    r#"flatten(flatten(group(a, by: {h: truncate(ts, "20 seconds")}).(value.(xs.{x: it, h})))).x"#,
    r#"flatten(group(a, by: {h: truncate(ts, "20 seconds")}).(value.(xs.{x: it, h})))"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds")}).{h, g: group(value, by: {v}).{v, n: count(value), d: value.d}}"#,
    r#"(group(a, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value)})[n > 1].h"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds")}).{h, first: value[0].id, last: value[-1].id, some: value[1:].id}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds")}).{h, d: distinct(value.d), top: sort(value, by: {d: desc(d)})[:2].{id, d}}"#,
    r#"group(a[v > 0], by: {h: truncate(ts, "20 seconds")}).{h, r: sum(value.(10 / (v - 1)))}"#,
    r#"group(a, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value), names: s[id = 1].v}"#,
    // Sessions.
    r#"flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "10 seconds").{v, start, end, n: count(value), ids: value.id}))"#,
    r#"flatten(group(a, by: {k}).(sessions(value, at: ts, gap: "5 seconds").{k, start, end, n: count(value), d: value.d}))"#,
    r#"flatten(group(a, by: {k, tx}).(sessions(value, at: ts, gap: "0 seconds").{k, tx, start, end, n: count(value)}))"#,
    r#"(flatten(group(a, by: {f}).(sessions(value, at: ts, gap: "15 seconds").{f, start, n: count(value)})))[n > 1].{start, n}"#,
    r#"flatten(group(a[v > 1], by: {k}).(sessions(value, at: ts, gap: "5 seconds").{k, start, end, n: count(value)}))"#,
];

fn final_kinds(seed: u64) -> Vec<(&'static str, Kind_)> {
    let late = |n: u64| [0, 5, 15, 40][(n % 4) as usize];
    let parts = |n: u64| 1 + (n % 3) as i64;
    vec![
        (
            "a",
            Kind_::Log {
                parts: parts(seed),
                late: late(seed / 3),
            },
        ),
        (
            "b",
            Kind_::Log {
                parts: parts(seed / 5),
                late: late(seed / 7),
            },
        ),
        ("s", Kind_::Still),
    ]
}

fn wanted(query: &str) -> bool {
    let only = std::env::var("NQL_QUERY").ok();
    only.is_none_or(|only| query.contains(&only))
}

/// The shortest failure among runs of a few steps, for a query that fails.
fn shortest(run: impl Fn(u64, usize) -> std::result::Result<(), String>) -> Option<String> {
    let mut best: Option<String> = None;
    for steps in [1, 2, 3, 4, 6, 12, 20] {
        for seed in 0..setting("NQL_SHRINK", 300) {
            if let Err(e) = run(seed, steps) {
                if best
                    .as_ref()
                    .is_none_or(|b| e.lines().count() < b.lines().count())
                {
                    best = Some(e);
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    best
}

#[test]
fn final_rows() {
    check_finals(&FINAL.iter().map(|q| q.to_string()).collect::<Vec<_>>());
}

fn check_finals(queries: &[String]) {
    if std::env::var("RUST_BACKTRACE").is_err() {
        std::panic::set_hook(Box::new(|_| {}));
    }
    let mut failures = Vec::new();
    let quiet = std::env::var("NQL_QUIET").is_ok();
    let (mut hold, mut refused, mut rows, mut early) = (0, 0, 0, 0);
    for query in queries.iter().filter(|q| wanted(q)) {
        let mut all = Did::default();
        let mut failed = None;
        let from = setting("NQL_FROM", 0);
        'seeds: for seed in from..from + setting("NQL_SEEDS", 60) {
            for load in [false, true] {
                match finals(&final_kinds(seed), query, seed, 12, load) {
                    Ok(did) => {
                        all.rows += did.rows;
                        all.early += did.early;
                        all.most = all.most.max(did.most);
                    }
                    Err(e) => {
                        failed = Some(e);
                        break 'seeds;
                    }
                }
            }
        }
        match failed {
            Some(e) if !e.starts_with("query") => {
                refused += 1;
                if !quiet {
                    println!("REFUSED {query}\n    {e}");
                }
            }
            Some(e) => {
                println!("FAILS   {query}");
                let load = e.contains("load true");
                let run = |seed: u64, steps| {
                    finals(&final_kinds(seed), query, seed, steps, load).map(|_| ())
                };
                failures.push(shortest(run).unwrap_or(e));
            }
            None => {
                (hold, rows, early) = (hold + 1, rows + all.rows, early + all.early);
                if !quiet {
                    println!("ok      {query} {all:?}");
                }
            }
        }
    }
    println!("{hold} hold, {refused} refused; {rows} rows, {early} before the end");
    report(failures);
}

// --- Mixed kinds of change ----------------------------------------------------

const MIXED: &[&str] = &[
    "sessions(a, at: ts, gap: \"10 seconds\")",
    "sessions(u, at: ts, gap: \"5 seconds\")",
    "sessions(u, at: add_seconds(ts, v * 5), gap: \"5 seconds\").{start, end, value}",
    "sessions(u, at: add_seconds(ts, 10 // v), gap: \"0 seconds\").{start, end, ids: value.id}",
    "sessions(a, at: add_seconds(ts, v * lim), gap: \"5 seconds\").{start, end, value}",
    "sessions(union_all(a, u), at: add_seconds(ts, v), gap: \"2 seconds\").{start, n: count(value), d: max(value.d)}",
    "sessions(a, at: ts::date, gap: \"5 seconds\").{start, end, n: count(value)}",
    "u.{id, x: sessions(clicks, at: ts, gap: \"5 seconds\").{start, end, v: value[0].id, w: value[-1].id}}",
    "u.{o: id, x: sessions(a[id = o], at: add_seconds(ts, lim), gap: \"5 seconds\").value.v}",
    "group(u, by: {v}).{v, x: sessions(sort(value, by: {d}), at: ts, gap: \"5 seconds\")}",
    "sessions(a, at: ts, gap: \"5 seconds\")[-1].value.id",
    "sort(sessions(u, at: ts, gap: \"5 seconds\"), by: {n: desc(count(value))})[:2].{start, value}",
    "sessions(sessions(a, at: ts, gap: \"5 seconds\").{t: end, n: count(value)}, at: t, gap: \"20 seconds\").{start, value}",
    "a.{id, w: who.v}",
    "a.{id, w: who.{v, d}}",
    "a[(who.v > 1) ?? false].id",
    "a.{id, w: same.v}",
    "group(a.{v, w: same.v}, by: {w}).{w, n: count(value)}",
    "group(a.{v, w: who.v}, by: {w}).{w, n: count(value)}",
    "u.{id, n: count(clicks)}",
    "u.{id, c: clicks.id, m: max(clicks.d)}",
    "u.{id, last: sort(clicks, by: {t: desc(ts)})[:2].id}",
    "u.{id, w: clicks.who.v}",
    "a.{id, m: count(b_rows)}",
    "a.{id, m: b_rows[v > lim].d}",
    "sum(a.b_rows.(count(xs)))",
    "count(a[has_value(who)])",
    "group(a, by: {v}).{v, hi: max(value[k = 1].d)}",
    "group(a, by: {v}).{v, hi: max(value[k = 1].id)}",
    "group(a, by: {v}).{v, hi: max(value[id != k].d)}",
    "group(a, by: {v}).{v, hi: max(value[(k = 1) ?? false].d)}",
    "group(a, by: {v}).{v, n: count(value[id > 1])}",
    "group(a, by: {v}).{v, n: count(value.d)}",
    "group(a, by: {v}).{v, n: max(value.(id + 1)), m: max(value.{e: d}.e)}",
    "group(a, by: {v}).{v, n: max(value.{e: [d, 1.0]}.e[0])}",
    "group(a, by: {v}).{v, n: max(value.(max(xs)))}",
    "group(a, by: {v}).{v, l: 1}",
    "group(a[k > 0], by: {v}).{v, n: count(value)}",
    "group(a.{e: d, x: id, tx}, by: {tx}).{tx, n: max(value.e)}",
    "count(a.{e: d, x: id, tx})",
    "a[v > lim].id",
    "a[lim >= v].{id, d}",
    "a[v > 10 // (lim - 3)].id",
    "a[10 // (v - 1) > lim].id",
    "a[v = 1 and k = lim].id",
    "a[ts > add_seconds(now, -15)].id",
    "count(a[ts > add_seconds(now, -15)])",
    "group(a[ts > add_seconds(now, -15)], by: {v}).{v, n: count(value), d: max(value.d)}",
    "a[:lim].id",
    "a[-2:].id",
    "a[lim]",
    "sort(a, by: {d: desc(d)})[:lim].{id, d}",
    "{n: count(a), l: lim}",
    "{n: count(a), l: lim, m: max(a.d), b: count(b)}",
    "group(a, by: {g: d}).{g, n: count(value), lo: min(value.d), hi: max(value.d)}",
    "group(a, by: {g: f}).{g, n: count(value), lo: min(value.f), hi: max(value.f)}",
    "group(a, by: {g: tx}).{g, n: count(value), lo: min(value.tx), hi: max(value.tx)}",
    "group(a, by: {g: k}).{g, n: count(value), hi: max(value.k), any: any(value.(v > 2))}",
    "group(a, by: {v}).{v, hi: max(value[k = 1].d), lo: min(value[v > id].d), n: count(value[k = 0])}",
    "group(a, by: {v}).{v, hi: max(value[k = 1].f), lo: min(value[v > id].f)}",
    "group(a, by: {d, f}).{d, f, n: count(value)}",
    "group(a, by: {v}).{v, t: sum(value.d), m: avg(value.f)}",
    "group(a, by: {xs}).{xs, n: count(value)}",
    "group(a, by: {d}).{d, l: lim}",
    "group(a, by: {d}).{d, n: count(value), l: s[id = 1].d}",
    "{lo: min(a.d), hi: max(a.d), lf: min(a.f), hf: max(a.f), s: sum(a.d), t: sum(a.f)}",
    "{lo: min(a[k = 1].d), hi: max(a[v > id].d)}",
    "sum(a.(10 // v))",
    "min(a.(10 // v))",
    "group(a, by: {k}).{k, s: sum(value.(10 // v))}",
    "group(a, by: {g: 10 // v}).{g, n: count(value)}",
    "distinct(a.d)",
    "distinct(a.f)",
    "distinct(a.{d, tx})",
    "union(a.d, b.d)",
    "union(s.d, a.d)",
    "union_all(a.id, b.id)",
    "union_all(s.id, a.id)",
    "union_all(a.id, u.id)[:3]",
    "union(a.d, u.d)[-2:]",
    "distinct(union_all(a.d, b.d))",
    "count(union_all(a, u))",
    "sort(a, by: {f}).{id, f}",
    "sort(a, by: {d, tx: desc(tx)}).id",
    "sort(union_all(a.d, u.d))",
    "flatten(a.xs)",
    "flatten(a.xs)[:4]",
    "flatten(a.xs)[-3:]",
    "group(flatten(a.{v, x: xs}.(x.{x: it, v})), by: {x}).{x, n: count(value), m: max(value.v)}",
    "flatten(a.xs[it > lim])",
    "u.{id, v, mine: a[id = v].id}",
    "u.{o: id, n: count(a[id = o]), t: sum(a[id = o].d), m: max(a[id = o].d)}",
    "u.{o: id, last: sort(a[id = o], by: {ts: desc(ts)})[:2].{id, ts}}",
    "u.{o: id, big: a[v > o].id}",
    "u.{o: d, m: a[d = o].{id, d}}",
    "u.{o: f, m: a[f = o].{id, f}}",
    "u.{o: tx, m: a[tx = o].{id, tx}}",
    "u.{o: k, m: a[(k = o) ?? false].{id, d}, first: a[(k = o) ?? false][0].d}",
    "u.{o: id, m: a[id = o and v > lim].d}",
    "u.{o: id, m: a[id = o and ts > add_seconds(now, -15)].d}",
    "u.{o: id, n: count(a), l: lim}",
    "a.{o: id, w: u[id = o].d}",
    "a.{o: id, w: s[id = o].d}",
    "a.{o: id, w: s[id = o][0].d}",
    "(a.{o: id, w: u[id = o][0].d})[(w > 1.0) ?? false]",
    "a.{o: id, w: b[id = o].d}",
    "a.{o: id, w: b[id = o and v > lim].d}",
    "a.{o: id, before: a[id = o].v}",
    "a.{v, l: lim}",
    "(a.{v, t: v * lim})[t > 3]",
    "group(a.{v, l: lim}, by: {l}).{l, n: count(value), d: max(value.v)}",
    "group(a.{v, t: v // lim}, by: {t}).{t, n: count(value)}",
    "group(a, by: {v}).{v, x: value[lim].id}",
    "group(a, by: {v}).{v, last: value[-1].id, top: sort(value, by: {d: desc(d)})[:2].{id, d}}",
    "group(a, by: {v}).{v, m: sum(value.d) / lim}",
    "group(a, by: {v}).{v, g: group(value, by: {k}).{k, n: count(value), d: max(value.d)}}",
    "group(group(a, by: {v, k}).{v, k, n: count(value)}, by: {v}).{v, n: sum(value.n), g: count(value)}",
    "group(a, by: {v}).{v, d: distinct(value.d), n: count(distinct(value.f))}",
    "sort(group(a, by: {d}).{d, n: count(value)}, by: {n: desc(n)})[:2]",
    "(group(a, by: {d}).{d, n: count(value)})[n > lim]",
    "max(group(a, by: {d}).{n: count(value)}.n)",
    "group(a, by: {v}, into: {n: count(it), d: max(d)})",
    "{a: group(a, by: {v}).{v, n: count(value)}, n: count(a), l: lim}",
    "{g: group(a, by: {v}).{v, n: count(value)}, h: group(a, by: {k}).{k, d: max(value.d)}}",
    "{g: group(a, by: {v}).{v, n: count(value)}, s: s.id}",
    "a.{id, share: v / count(a)}",
    "a[v = max(a.v)].id",
    "a.{id, r: 10 // v}",
    "a.{id, r: 10 // v}.r::?list(int)",
    "a.tx::list(int)",
    "a.tx::?list(int)",
    "a.{n: tx::?int}",
    "a.{id, first: xs[0], n: count(xs), t: sum(xs), top: sort(xs)[:1]}",
    "a[count(xs) > lim].{id, xs}",
    "join(a.tx, \",\")",
    "any(a.(v > lim))",
    "all(a.(10 // v > 1))",
    "a[k > 0].id",
    "has_value(a[0])",
    "a[0].d ?? 1.0",
    "s.{o: id, n: count(a[id = o])}",
    "s.{o: id, n: count(a[v > o]), l: lim}",
    "sort(a, by: {v})[1:3].id",
    "sort(sort(a, by: {v}), by: {k}).{id, v, k}",
    "recurse(a[v > 2].id, n => a[id = n and v > 2].v)",
    "flatten(group(a, by: {k}).(sessions(value, at: ts, gap: \"5 seconds\").{k, start, n: count(value)}))",
    "sessions(a, at: ts, gap: \"5 seconds\").{start, end, ids: value.id}",
    "group(a, by: {h: truncate(ts, \"10 seconds\")}).{h, n: count(value), d: value.d}",
    "group(flatten(a.(windows(ts, \"20 seconds\", \"10 seconds\").{w: it, v: v})), by: {w}).{w, n: count(value)}",
    "entries({x: lim, y: count(a)}::dynamic)",
    "{d: a::dynamic}.d.v",
];

fn mixed_kinds(seed: u64) -> Vec<(&'static str, Kind_)> {
    let one = 1 + ((seed / 2) % 2) as i64;
    vec![
        (
            "a",
            Kind_::Log {
                parts: one,
                late: 40,
            },
        ),
        (
            "b",
            Kind_::Log {
                parts: 3 - one,
                late: 100,
            },
        ),
        ("u", Kind_::Table),
        ("lim", Kind_::Value),
        ("now", Kind_::Value),
        ("s", Kind_::Still),
    ]
}

fn check_current(queries: &[String]) {
    if std::env::var("RUST_BACKTRACE").is_err() {
        std::panic::set_hook(Box::new(|_| {}));
    }
    let mut failures = Vec::new();
    let (mut bulk, mut built, mut not) = (0, 0, 0);
    for query in queries.iter().filter(|q| wanted(q)) {
        let mut failed = None;
        let mut columns = false;
        let from = setting("NQL_FROM", 0);
        for seed in from..from + setting("NQL_SEEDS", 40) {
            match current(&mixed_kinds(seed), query, seed, 8, seed % 3 == 0) {
                Ok(took) => columns |= took,
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        match failed {
            Some(e) if !e.starts_with("query") => {
                not += 1;
                if std::env::var("NQL_NOT").is_ok() {
                    println!("NOT {query}\n    {e}");
                }
            }
            Some(e) => {
                println!("FAILS   {query}");
                let load = e.contains("load true");
                let run = |seed: u64, steps| {
                    current(&mixed_kinds(seed), query, seed, steps, load).map(|_| ())
                };
                failures.push(shortest(run).unwrap_or(e));
            }
            None => built += 1,
        }
        bulk += u32::from(columns);
    }
    println!("steps {STEPS:?}, errors {ERRORS:?}");
    println!("{built} hold, {bulk} by columns, {not} not built");
    report(failures);
}

#[test]
fn mixed() {
    check_current(&MIXED.iter().map(|q| q.to_string()).collect::<Vec<_>>());
}

/// Queries, each with whether its rows are taken as columns.
#[test]
fn by_columns() {
    let world = World::new(&mixed_kinds(0));
    for query in MIXED {
        let Ok(built) = world.build(query) else {
            continue;
        };
        let options = ViewOptions {
            whole: false,
            moves: None,
            every_node: false,
        };
        let view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
        println!("{} {query}", view.takes_columns());
    }
}

// --- A generator over these sources -------------------------------------------

/// What a field holds.
#[derive(Clone, Debug)]
enum T {
    Int,
    Maybe,
    Dec,
    Flt,
    Txt,
    Time,
    Ints,
    Rows(Vec<(String, T)>),
}

type Fields = Vec<(String, T)>;

struct Gen {
    rng: Rng,
    names: usize,
    /// For final rows: only the logs and what stays, bounded in time.
    finals: bool,
    /// Of one log, what may be taken as columns.
    plain: bool,
}

fn stored_fields() -> Fields {
    let fields = [
        ("id", T::Int),
        ("ts", T::Time),
        ("v", T::Int),
        ("k", T::Maybe),
        ("d", T::Dec),
        ("f", T::Flt),
        ("tx", T::Txt),
        ("xs", T::Ints),
    ];
    fields
        .into_iter()
        .map(|(n, t)| (n.to_string(), t))
        .collect()
}

impl Gen {
    fn name(&mut self) -> String {
        self.names += 1;
        format!("n{}", self.names)
    }

    /// A field of a type that `wanted` takes.
    fn field(&mut self, of: &Fields, wanted: fn(&T) -> bool) -> Option<String> {
        let found: Vec<&(String, T)> = of.iter().filter(|(_, t)| wanted(t)).collect();
        (!found.is_empty()).then(|| self.rng.pick(&found).0.clone())
    }

    fn int(&mut self, of: &Fields) -> String {
        let field = self.field(of, |t| matches!(t, T::Int));
        let one = field.unwrap_or_else(|| "2".into());
        match self.rng.below(9) {
            0 => self.rng.below(4).to_string(),
            1 if !self.finals && !self.plain => "lim".into(),
            2 => format!("({one} + {})", self.rng.below(3)),
            3 => format!("(10 // {one})"),
            4 => match self.field(of, |t| matches!(t, T::Maybe)) {
                Some(maybe) => format!("({maybe} ?? {})", self.rng.below(3)),
                None => one,
            },
            _ => one,
        }
    }

    fn test(&mut self, of: &Fields) -> String {
        let op = *self.rng.pick(&["=", "<", ">", "<=", ">=", "!="]);
        let one = match self.rng.below(12) {
            0 => self
                .field(of, |t| matches!(t, T::Maybe))
                .map(|k| format!("(({k} = 1) ?? false)")),
            1 => self
                .field(of, |t| matches!(t, T::Maybe))
                .map(|k| format!("{k} {op} 1")),
            2 => {
                self.field(of, |t| matches!(t, T::Time))
                    .map(|ts| match self.finals || self.plain {
                        true => format!("{ts} > \"2023-11-14T22:15:00Z\"::timestamp"),
                        false => format!("{ts} {op} add_seconds(now, -{})", self.rng.below(5) * 10),
                    })
            }
            3 => self
                .field(of, |t| matches!(t, T::Txt))
                .map(|s| format!("{s} {op} \"a\"")),
            4 => self
                .field(of, |t| matches!(t, T::Dec))
                .map(|d| format!("{d} {op} 1.0")),
            5 => self
                .field(of, |t| matches!(t, T::Flt))
                .map(|d| format!("{d} {op} 0.0")),
            6 => self
                .field(of, |t| matches!(t, T::Ints))
                .map(|x| format!("count({x}) {op} 1")),
            7 => self
                .field(of, |t| matches!(t, T::Txt))
                .map(|s| format!("(({s}::?int = 1) ?? false)")),
            _ => None,
        };
        one.unwrap_or_else(|| {
            let (a, b) = (self.int(of), self.int(of));
            format!("{a} {op} {b}")
        })
    }

    fn predicate(&mut self, of: &Fields) -> String {
        match self.rng.below(6) {
            0 => format!("{} and {}", self.test(of), self.test(of)),
            1 => format!("({} or {})", self.test(of), self.test(of)),
            2 => format!("not ({})", self.test(of)),
            _ => self.test(of),
        }
    }

    /// Something of a list of `of`, and what it is.
    fn folded(&mut self, list: &str, of: &Fields) -> (String, T) {
        let scalar = |t: &T| !matches!(t, T::Rows(_) | T::Ints);
        let list = match self.rng.below(4) {
            0 => format!("{list}[{}]", self.predicate(of)),
            _ => list.to_string(),
        };
        let field = self.field(of, scalar);
        let ty = |name: &str| of.iter().find(|(n, _)| n == name).unwrap().1.clone();
        match (self.rng.below(7), field) {
            (0 | 1, _) | (_, None) => (format!("count({list})"), T::Int),
            (2 | 3, Some(field)) => {
                let which = *self.rng.pick(&["min", "max"]);
                let t = match ty(&field) {
                    T::Int => T::Maybe,
                    // Of which no text is written that takes a null.
                    _ => T::Rows(Vec::new()),
                };
                (format!("{which}({list}.{field})"), t)
            }
            (4, _) => {
                let int = self.int(of);
                (format!("sum({list}.({int}))"), T::Int)
            }
            (5, Some(field)) => {
                let op = *self.rng.pick(&["distinct", "sort"]);
                (format!("{op}({list}.{field})"), T::Rows(Vec::new()))
            }
            (_, Some(_)) => {
                let test = self.test(of);
                let which = *self.rng.pick(&["any", "all"]);
                (format!("({which}({list}.({test})))"), T::Rows(Vec::new()))
            }
        }
    }

    fn source(&mut self) -> String {
        let names: &[&str] = match self.finals {
            true => &["a", "a", "a", "a", "b"],
            false if self.plain => &["a"],
            false => &["a", "a", "a", "b", "u", "s"],
        };
        self.rng.pick(names).to_string()
    }

    /// A list of rows: its text and its fields.
    fn list(&mut self, depth: usize, outer: &Fields) -> (String, Fields) {
        if depth == 0 {
            let source = self.source();
            let mut of = stored_fields();
            if self.rng.one_in(5) && !self.plain {
                let found = match source.as_str() {
                    "a" if !self.finals => vec![
                        ("who.v", T::Maybe),
                        ("same.v", T::Maybe),
                        ("b_rows", T::Rows(stored_fields())),
                    ],
                    "a" => vec![("same.v", T::Maybe)],
                    "u" => vec![("clicks", T::Rows(stored_fields()))],
                    _ => Vec::new(),
                };
                if !found.is_empty() {
                    let (link, ty) = self.rng.pick(&found).clone();
                    let name = self.name();
                    of.push((name.clone(), ty));
                    let text = format!("{source}.{{id, ts, v, k, d, f, tx, xs, {name}: {link}}}");
                    return (format!("({text})"), of);
                }
            }
            return (source, of);
        }
        let (list, of) = self.list(depth - 1, outer);
        let paren = |list: &str| match list.chars().all(|c| c.is_alphanumeric()) {
            true => list.to_string(),
            false => format!("({list})"),
        };
        let scalar = |t: &T| !matches!(t, T::Rows(_));
        let step = match self.plain {
            true => *self.rng.pick(&[0, 2, 2, 6, 6]),
            false if self.rng.one_in(sessions_in()) => 100,
            false => self.rng.below(if self.finals { 9 } else { 12 }),
        };
        match step {
            100 => {
                let Some(time) = self.field(&of, |t| matches!(t, T::Time)) else {
                    return (list, of);
                };
                let (name, other) = (self.name(), self.name());
                let gap = self.rng.below(4) * 5;
                let at = match self.rng.below(4) {
                    0 if !self.finals => format!("add_seconds({time}, {})", self.int(&of)),
                    _ => time,
                };
                let (folded, ty) = match self.rng.one_in(3) {
                    true => ("value".to_string(), T::Rows(of.clone())),
                    false => self.folded("value", &of),
                };
                let made = |keys: &str| format!("{{{keys}start, end, {name}: {folded}}}");
                let mut fields = vec![
                    ("start".to_string(), T::Time),
                    ("end".to_string(), T::Time),
                    (name.clone(), ty),
                ];
                if !self.finals && self.rng.one_in(2) {
                    let text = format!(
                        "sessions({list}, at: {at}, gap: \"{gap} seconds\").{}",
                        made("")
                    );
                    return (text, fields);
                }
                // A key written in several ways: see the test of that.
                let written: fn(&T) -> bool = match self.finals {
                    true => |t| matches!(t, T::Int | T::Maybe | T::Txt | T::Time),
                    false => |t| !matches!(t, T::Rows(_)),
                };
                let Some(by) = self.field(&of, written) else {
                    return (list, of);
                };
                fields.push((
                    other.clone(),
                    of.iter().find(|(n, _)| *n == by).unwrap().1.clone(),
                ));
                let made = made(&format!("{other}, "));
                let text = format!(
                    "flatten(group({list}, by: {{{other}: {by}}}).(sessions(value, at: {at}, gap: \"{gap} seconds\").{made}))"
                );
                (text, fields)
            }
            0 | 1 => (format!("{}[{}]", paren(&list), self.predicate(&of)), of),
            2 | 3 => {
                // Some fields as they are, and new ones.
                let mut fields = Fields::new();
                let mut text = Vec::new();
                for (name, ty) in &of {
                    if self.rng.one_in(2) {
                        text.push(name.clone());
                        fields.push((name.clone(), ty.clone()));
                    }
                }
                for _ in 0..1 + self.rng.below(2) {
                    let name = self.name();
                    let rows = self.field(&of, |t| matches!(t, T::Rows(f) if !f.is_empty()));
                    let (value, ty) = match (rows, self.rng.below(3)) {
                        (Some(rows), 0 | 1) => {
                            let ty = of.iter().find(|(n, _)| *n == rows).unwrap().1.clone();
                            let T::Rows(inner) = ty else { panic!() };
                            self.folded(&rows, &inner)
                        }
                        _ => (self.int(&of), T::Int),
                    };
                    text.push(format!("{name}: {value}"));
                    fields.push((name, ty));
                }
                (format!("{}.{{{}}}", paren(&list), text.join(", ")), fields)
            }
            // Rows of another list that go with each row.
            4 | 5 => {
                let own = self.field(&of, |t| matches!(t, T::Int));
                let time = self.field(&of, |t| matches!(t, T::Time));
                let (Some(own), Some(time)) = (own, time) else {
                    return (list, of);
                };
                let (o, t, m) = (self.name(), self.name(), self.name());
                let other = match self.finals {
                    true => self.rng.pick(&["a", "b", "b", "s"]).to_string(),
                    false => self.source(),
                };
                let mut tests = Vec::new();
                if self.finals || !self.rng.one_in(6) {
                    let key = *self.rng.pick(&["id", "v"]);
                    tests.push(format!("{key} = {o}"));
                }
                if self.finals || self.rng.one_in(4) {
                    let by = self.rng.below(4) as i64 * 10;
                    let op = *self.rng.pick(&["<", "<="]);
                    tests.push(format!("ts {op} add_seconds({t}, {by})"));
                    if self.rng.one_in(2) {
                        let op = *self.rng.pick(&[">", ">="]);
                        tests.push(format!("ts {op} add_seconds({t}, -{by})"));
                    }
                }
                if self.rng.one_in(3) || tests.is_empty() {
                    tests.push(self.test(&stored_fields()));
                }
                let tail = match self.rng.below(5) {
                    0 => ".{id, d}",
                    1 => "[0].d",
                    2 => "[1:].id",
                    _ => "",
                };
                let found = format!("{other}[{}]{tail}", tests.join(" and "));
                let mut keep: Vec<String> = Vec::new();
                let mut fields = Fields::new();
                for (name, ty) in of.iter().filter(|(_, t)| scalar(t)) {
                    if self.rng.one_in(2) {
                        keep.push(name.clone());
                        fields.push((name.clone(), ty.clone()));
                    }
                }
                let keep = keep.iter().map(|k| format!(", {k}")).collect::<String>();
                fields.push((o.clone(), T::Int));
                fields.push((t.clone(), T::Time));
                let (found, ty) = match tail {
                    "" if self.rng.one_in(2) => self.folded(&found, &stored_fields()),
                    "" => (found, T::Rows(stored_fields())),
                    _ => (found, T::Rows(Vec::new())),
                };
                fields.push((m.clone(), ty));
                let text = format!(
                    "{}.{{{o}: {own}, {t}: {time}{keep}, {m}: {found}}}",
                    paren(&list)
                );
                (text, fields)
            }
            6 | 7 => {
                let mut by = Vec::new();
                let mut fields = Fields::new();
                if self.finals || self.rng.one_in(4) {
                    let Some(time) = self.field(&of, |t| matches!(t, T::Time)) else {
                        return (list, of);
                    };
                    let name = self.name();
                    let window = *self.rng.pick(&["10 seconds", "20 seconds", "1 minute"]);
                    by.push(match self.rng.below(5) {
                        0 => format!("{name}: {time}"),
                        1 => format!("{name}: add_seconds({time}, 7)"),
                        _ => format!("{name}: truncate({time}, \"{window}\")"),
                    });
                    fields.push((name, T::Time));
                }
                for _ in 0..self.rng.below(3) {
                    let Some(field) = self.field(&of, |t| !matches!(t, T::Rows(_))) else {
                        break;
                    };
                    let name = self.name();
                    let ty = of.iter().find(|(n, _)| *n == field).unwrap().1.clone();
                    by.push(format!("{name}: {field}"));
                    fields.push((name, ty));
                }
                let keys: Vec<String> = fields.iter().map(|(n, _)| n.clone()).collect();
                let mut made = keys;
                let inner = of.clone();
                for _ in 0..1 + self.rng.below(2) {
                    let name = self.name();
                    let (text, ty) = match self.rng.below(6) {
                        0 => ("value".to_string(), T::Rows(inner.clone())),
                        1 => {
                            let field = self.field(&of, scalar);
                            let field = field.map_or_else(String::new, |f| format!("[0].{f}"));
                            (format!("value{field}"), T::Rows(Vec::new()))
                        }
                        _ => self.folded("value", &inner),
                    };
                    made.push(format!("{name}: {text}"));
                    fields.push((name, ty));
                }
                let text = format!(
                    "group({list}, by: {{{}}}).{{{}}}",
                    by.join(", "),
                    made.join(", ")
                );
                (text, fields)
            }
            8 => {
                let Some(rows) = self.field(&of, |t| matches!(t, T::Rows(f) if !f.is_empty()))
                else {
                    return (list, of);
                };
                let ty = of.iter().find(|(n, _)| *n == rows).unwrap().1.clone();
                let T::Rows(inner) = ty else { panic!() };
                (format!("flatten({}.{rows})", paren(&list)), inner)
            }
            9 => {
                let Some(by) = self.field(&of, scalar) else {
                    return (list, of);
                };
                let name = self.name();
                let by = match self.rng.one_in(2) {
                    true => format!("desc({by})"),
                    false => by,
                };
                (format!("sort({list}, by: {{{name}: {by}}})"), of)
            }
            10 => {
                let slice = match self.rng.below(6) {
                    0 => "[:2]",
                    1 => "[-2:]",
                    2 => "[1:3]",
                    3 => "[lim:]",
                    4 => "[:lim]",
                    _ => "[1:]",
                };
                (format!("{}{slice}", paren(&list)), of)
            }
            _ => {
                let Some(field) = self.field(&of, scalar) else {
                    return (list, of);
                };
                let ty = of.iter().find(|(n, _)| *n == field).unwrap().1.clone();
                let name = self.name();
                let of = vec![(name.clone(), ty)];
                (
                    format!("distinct({}.{{{name}: {field}}})", paren(&list)),
                    of,
                )
            }
        }
    }

    fn query(&mut self) -> String {
        let depth = 1 + self.rng.below(4);
        let (list, of) = self.list(depth, &Vec::new());
        if self.finals {
            return list;
        }
        let paren = format!("({list})");
        match self.rng.below(8) {
            0 | 1 => self.folded(&paren, &of).0,
            2 if !self.plain => {
                let (other, _) = self.list(1, &Vec::new());
                format!("{{x: {list}, y: {other}, z: lim}}")
            }
            3 if !self.plain => format!("{paren}[{}]", self.rng.below(3)),
            4 => {
                let (one, two) = (
                    self.folded(&paren, &of).0,
                    self.folded("a", &stored_fields()).0,
                );
                format!("{{x: {one}, y: {two}}}")
            }
            _ => list,
        }
    }
}

/// One step in this many of a generated query is of sessions.
fn sessions_in() -> usize {
    setting("NQL_SESSIONS", 12) as usize
}

fn generated(finals: bool, plain: bool) -> Vec<String> {
    let mut gen = Gen {
        rng: Rng::new(setting("NQL_GEN_SEED", 1)),
        names: 0,
        finals,
        plain,
    };
    let world = World::new(&mixed_kinds(0));
    let wanted = setting("NQL_GEN", 150) as usize;
    let mut found = Vec::new();
    let mut tried = 0;
    while found.len() < wanted && tried < 50 * wanted {
        tried += 1;
        gen.names = 0;
        let query = gen.query();
        match world.build(&query) {
            Ok(_) => {
                if std::env::var("NQL_SAY").is_ok() {
                    println!("GEN {query}");
                }
                found.push(query)
            }
            Err(e) if tried < 40 && std::env::var("NQL_NOT").is_ok() => {
                println!("NOT {query}\n   {e}")
            }
            Err(_) => {}
        }
    }
    println!("{} of {tried} built", found.len());
    found
}

#[test]
fn one_query() {
    let Ok(query) = std::env::var("NQL_ONE") else {
        return;
    };
    check_current(&[query.clone()]);
    check_finals(&[query]);
}

#[test]
fn mixed_generated() {
    check_current(&generated(false, false));
}

#[test]
fn columns_generated() {
    check_current(&generated(false, true));
}

#[test]
fn final_generated() {
    check_finals(&generated(true, false));
}

// --- What is kept --------------------------------------------------------------

/// The most kept while `steps` steps of final rows are taken.
fn final_most(query: &str, seed: u64, steps: usize) -> std::result::Result<usize, String> {
    let kinds = vec![
        ("a", Kind_::Log { parts: 2, late: 15 }),
        ("b", Kind_::Log { parts: 1, late: 5 }),
        ("s", Kind_::Still),
    ];
    let mut rng = Rng::new(seed);
    let mut world = World::new(&kinds);
    let built = world.build(query)?;
    let Some(mut finals) = Finals::new(&world, &built)? else {
        return Err("refused: arrival".into());
    };
    world.starts(&mut rng);
    let mut kept = 0;
    let mut result = Ok(());
    for step in 0..steps {
        let clock = step as i64 * 10;
        let mut changes = Vec::new();
        for hold in &mut world.holds {
            for change in hold.change(&mut rng, clock) {
                if let SourceChange::Table(change) = change {
                    changes.push((hold.name.to_string(), change));
                }
            }
        }
        let passed = passed(&world, &finals.sources);
        if let Err(e) = finals.step(changes, passed) {
            result = Err(e);
            break;
        }
        finals.given.clear();
        kept = finals.closing.kept();
    }
    result.map(|()| kept)
}

#[test]
fn final_keeps() {
    let mut queries: Vec<String> = FINAL.iter().map(|q| q.to_string()).collect();
    queries.extend(generated(true, false));
    let mut grows = 0;
    for query in queries.iter().filter(|q| wanted(q)) {
        let mean = |steps: usize| -> Option<usize> {
            let mut all = 0;
            for seed in 0..4 {
                let most = AssertUnwindSafe(|| final_most(query, seed, steps));
                all += catch_unwind(most).ok()?.ok()?;
            }
            Some(all / 4)
        };
        let (Some(few), Some(many)) = (mean(80), mean(320)) else {
            continue;
        };
        if many > few * 2 + 20 {
            grows += 1;
            println!("GROWS {few} {many} {query}");
        }
    }
    println!("{grows} grow");
}

/// What explain says each node keeps against what it does, over logs that go on.
#[test]
fn explained() {
    use nql::maintain::Growth;
    let mut queries: Vec<String> = MIXED.iter().map(|q| q.to_string()).collect();
    queries.extend(generated(false, true));
    queries.extend(generated(false, false));
    let kinds = vec![
        (
            "a",
            Kind_::Log {
                parts: 2,
                late: 100_000,
            },
        ),
        (
            "b",
            Kind_::Log {
                parts: 1,
                late: 100_000,
            },
        ),
        ("u", Kind_::Table),
        ("lim", Kind_::Value),
        ("now", Kind_::Value),
        ("s", Kind_::Still),
    ];
    let mut wrong = 0;
    for query in queries.iter().filter(|q| wanted(q)) {
        let run = |steps: usize| {
            let mut rng = Rng::new(5);
            let mut world = World::new(&kinds);
            let built = world.build(query).ok()?;
            let options = ViewOptions {
                whole: false,
                moves: None,
                every_node: false,
            };
            let mut view = View::new(&built.plan, built.root, &world.catalog, options).ok()?;
            let sources: Vec<(SourceId, String)> =
                view.sources().map(|s| (s.id, s.name.to_string())).collect();
            world.starts(&mut rng);
            for step in 0..steps {
                let mut changes = Vec::new();
                for (id, name) in &sources {
                    let hold = world.holds.iter_mut().find(|h| h.name == name).unwrap();
                    let change = match (step, hold.kind) {
                        (0, Kind_::Table) => {
                            let rows = hold.rows.values().cloned().map(RowChange::Insert);
                            vec![SourceChange::Table(TableChange::Rows(rows.collect()))]
                        }
                        (0, Kind_::Value | Kind_::Still) => {
                            vec![SourceChange::Value(Held::new(hold.now(), &hold.ty))]
                        }
                        _ => hold.change(&mut rng, step as i64 * 10),
                    };
                    if step == 0 && change.is_empty() {
                        let none = TableChange::Append {
                            part: 0,
                            rows: Vec::new(),
                        };
                        changes.push((*id, SourceChange::Table(none)));
                    }
                    changes.extend(change.into_iter().map(|change| (*id, change)));
                }
                view.step(changes).ok()?;
            }
            Some((view.kept(), view.explain()))
        };
        let run = |steps| catch_unwind(AssertUnwindSafe(|| run(steps))).ok().flatten();
        let (Some((few, says)), Some((many, _))) = (run(60), run(240)) else {
            continue;
        };
        for &(node, entries, _) in &many {
            let before = few
                .iter()
                .find(|(n, ..)| *n == node)
                .map_or(0, |(_, n, _)| *n);
            let grew = entries > before * 2 + 8;
            let said = says.keeps.iter().find(|h| h.node == node);
            let fault = match said.map(|h| &h.growth) {
                None => grew,
                Some(Growth::Bounded(Some(n))) => entries > *n + 1,
                Some(Growth::Bounded(None)) => grew,
                Some(_) => false,
            };
            let source = says.sources.iter().any(|(_, _, kept)| *kept);
            if fault && !(said.is_none() && source) {
                wrong += 1;
                println!(
                    "WRONG {before} {entries} {:?} {query}",
                    said.map(|h| (h.what, &h.growth))
                );
            }
        }
        // And what it says grows with the input though nothing grows.
        for holds in &says.keeps {
            let count = |kept: &[(nql::plan::node::NodeId, usize, usize)]| {
                kept.iter()
                    .find(|(n, ..)| *n == holds.node)
                    .map_or(0, |(_, n, _)| *n)
            };
            if holds.growth == Growth::Input
                && count(&many) <= 3
                && std::env::var("NQL_NOT").is_ok()
            {
                println!("MORE {} {} {query}", count(&many), holds.what);
            }
        }
    }
    println!("{wrong} wrong");
}

/// What each node keeps after 60 and 240 steps, and what explain says.
#[test]
fn what_is_kept() {
    let Ok(queries) = std::env::var("NQL_KEEPS") else {
        return;
    };
    let kinds = vec![
        (
            "a",
            Kind_::Log {
                parts: 1,
                late: 100_000,
            },
        ),
        (
            "b",
            Kind_::Log {
                parts: 1,
                late: 100_000,
            },
        ),
        ("u", Kind_::Table),
        ("lim", Kind_::Value),
        ("now", Kind_::Value),
        ("s", Kind_::Still),
    ];
    for query in queries.split(';') {
        println!("{query}");
        for steps in [60, 240] {
            let mut rng = Rng::new(5);
            let mut world = World::new(&kinds);
            let built = world.build(query).unwrap();
            let options = ViewOptions {
                whole: false,
                moves: None,
                every_node: false,
            };
            let mut view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
            let sources: Vec<(SourceId, String)> =
                view.sources().map(|s| (s.id, s.name.to_string())).collect();
            world.starts(&mut rng);
            for step in 0..steps {
                let mut changes = Vec::new();
                for (id, name) in &sources {
                    let hold = world.holds.iter_mut().find(|h| h.name == name).unwrap();
                    if step == 0 && matches!(hold.kind, Kind_::Value | Kind_::Still | Kind_::Table)
                    {
                        let first = SourceChange::Value(Held::new(hold.now(), &hold.ty));
                        changes.push((*id, first));
                        continue;
                    }
                    let change = hold.change(&mut rng, step as i64 * 10);
                    changes.extend(change.into_iter().map(|change| (*id, change)));
                    if step == 0 {
                        let none = TableChange::Append {
                            part: 0,
                            rows: Vec::new(),
                        };
                        changes.push((*id, SourceChange::Table(none)));
                    }
                }
                view.step(changes).unwrap();
            }
            let rows: Vec<(&str, usize)> =
                world.holds.iter().map(|h| (h.name, h.rows.len())).collect();
            println!(
                "  after {steps} steps, columns {}, rows {rows:?}",
                view.takes_columns()
            );
            for (node, entries, _) in view.kept() {
                println!("    keeps {entries} at {node:?}");
            }
            for holds in view.explain().keeps {
                println!(
                    "    says {:?} {} {:?}",
                    holds.node, holds.what, holds.growth
                );
            }
        }
    }
}

// --- Rewrites in a single run ----------------------------------------------------

/// The plan as built against each rewrite of it, on the same data.
#[test]
fn rewrites() {
    use nql::optimize::{lifted_out, matches, push_down};
    std::panic::set_hook(Box::new(|_| {}));
    let mut queries: Vec<String> = MIXED.iter().map(|q| q.to_string()).collect();
    queries.extend(generated(false, false));
    let (mut runs, mut loses, mut failures) = (0, 0, Vec::new());
    for query in queries.iter().filter(|q| wanted(q)) {
        'seeds: for seed in 0..setting("NQL_SEEDS", 10) {
            let mut rng = Rng::new(seed);
            let mut world = World::new(&mixed_kinds(seed));
            let Ok(built) = world.build(query) else { break };
            world.starts(&mut rng);
            for hold in &mut world.holds {
                // Now and then a log is empty.
                if matches!(hold.kind, Kind_::Log { .. }) && !rng.one_in(4) {
                    for step in 0..1 + rng.below(3) {
                        hold.change(&mut rng, step as i64 * 10);
                    }
                }
            }
            let catalog = world.values();
            let run = |plan: &nql::plan::node::Plan, root| {
                let run = || Executor::new(&catalog).execute(plan, root).map_err(|e| e.0);
                match catch_unwind(AssertUnwindSafe(run)) {
                    Ok(result) => result,
                    Err(_) => Err("PANIC".into()),
                }
            };
            let plain = run(&built.plan, built.root);
            let out = lifted_out(&built.plan, built.root);
            let matched = matches(&built.plan, built.root);
            let both = matches(&out.plan, out.root);
            let mut pushed = out.plan.clone();
            push_down(&mut pushed, out.root, &catalog);
            let plans = [
                ("lifted_out", run(&out.plan, out.root)),
                ("matches", run(&matched.plan, matched.root)),
                ("both", run(&both.plan, both.root)),
                ("push_down", run(&pushed, out.root)),
            ];
            for (name, result) in plans {
                runs += 1;
                let fine = match (&plain, &result) {
                    (Ok(a), Ok(b)) => same(a, b),
                    (Err(_), Err(e)) => e != "PANIC",
                    (Err(_), Ok(_)) => {
                        loses += 1;
                        true
                    }
                    (Ok(_), Err(_)) => false,
                };
                if !fine {
                    let say = |r: &std::result::Result<Value, String>| match r {
                        Ok(v) => shown(v),
                        Err(e) => format!("error {e}"),
                    };
                    let mut data = String::new();
                    for hold in &world.holds {
                        data += &format!("    {} = {}\n", hold.name, shown(&hold.now()));
                    }
                    failures.push(format!(
                        "query {query}\n{name} seed {seed}\n{data}  built {}\n  after {}",
                        say(&plain),
                        say(&result)
                    ));
                    break 'seeds;
                }
            }
        }
    }
    println!("{runs} runs, {loses} lose an error");
    report(failures);
}

// --- Final rows by hand ----------------------------------------------------------

/// A row of the time `secs` with an id and a `v`.
fn plain(id: i64, secs: i64, v: i64) -> Value {
    Value::Struct(vec![
        Value::Int(id),
        Value::Timestamp(at(secs)),
        Value::Int(v),
        Value::Null,
        // The same number, with a digit more where the id is odd.
        decimal(
            if id % 2 == 1 {
                10 * v as i128
            } else {
                v as i128
            },
            (id % 2) as u32,
        ),
        Value::Float(v as f64),
        Value::Text("x".into()),
        Value::List(vec![Value::Int(v)]),
    ])
}

/// The rows given in each step, then `end`; each step: rows of `a` and of `b`
/// (id, time, v), in one partition each, no lateness. Checked against a run.
#[track_caller]
fn by_hand(query: &str, steps: &[(&[(i64, i64, i64)], &[(i64, i64, i64)])]) {
    let kinds = [
        ("a", Kind_::Log { parts: 1, late: 0 }),
        ("b", Kind_::Log { parts: 1, late: 0 }),
        ("s", Kind_::Still),
    ];
    let mut world = World::new(&kinds);
    let built = world.build(query).unwrap();
    let mut finals = match Finals::new(&world, &built) {
        Ok(finals) => finals.expect("rows that wait"),
        // Refusing is right too.
        Err(refused) => return println!("{query}: {refused}"),
    };
    let none = || TableChange::Append {
        part: 0,
        rows: Vec::new(),
    };
    let mut said = String::new();
    let mut took = Ok(());
    for (a, b) in steps {
        let mut changes = vec![("a".to_string(), none()), ("b".to_string(), none())];
        for (at, rows) in [a, b].into_iter().enumerate() {
            let sent = rows.iter().map(|&(id, secs, v)| (0, plain(id, secs, v)));
            let sent = world.holds[at].append(sent.collect()).into_iter();
            changes.extend(sent.map(|change| (["a", "b"][at].to_string(), change)));
        }
        let passed = passed(&world, &finals.sources);
        if took.is_err() {
            continue;
        }
        match finals.step(changes, passed) {
            Ok(rows) => said += &format!("  {passed:?} gives {}\n", shown(&Value::List(rows))),
            Err(e) => took = Err(e),
        }
    }
    let took = took.and_then(|()| finals.step(Vec::new(), Passed::Everything).map(|_| ()));
    let single = world.single(&built).unwrap();
    let checked = took.and_then(|()| accounted(&finals.given, &single, true));
    let late = finals.closing.late();
    assert!(
        checked.is_ok() && late == 0,
        "{query}\n{said}  {checked:?}, {late} late\n  single {}",
        shown(&single)
    );
}

#[test]
fn a_group_that_is_an_error_for_now() {
    // The window has one row, then two: 1 // (n - 1) is an error until then.
    by_hand(
        r#"(group(a, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value)})[1 // (n - 1) > 0].n"#,
        &[
            (&[(1, 0, 1)], &[]),
            (&[(2, 5, 1)], &[]),
            (&[(3, 25, 1), (4, 26, 1)], &[]),
        ],
    );
}

#[test]
fn a_row_that_another_of_its_source_rules_out() {
    // Rows with no row of the same log that names them, before or after.
    by_hand(
        "(a.{o: id, t: ts, n: count(a[v = o and ts > add_seconds(t, -20) and ts < add_seconds(t, 20)])})[n = 0].o",
        &[(&[(1, 20, 5)], &[]), (&[(5, 35, 1)], &[]), (&[(6, 65, 0)], &[]), (&[(7, 90, 0)], &[])],
    );
}

#[test]
fn a_row_at_the_watermark() {
    by_hand(
        "a.{o: id, t: ts, n: count(b[id = o and ts < t])}",
        &[(&[(1, 10, 0)], &[(1, 20, 0)]), (&[(2, 10, 0)], &[])],
    );
}

#[test]
fn a_window_whose_matches_end_before_it() {
    by_hand(
        r#"group(a.{o: id, ts, t: ts, m: b[id = o and ts < add_seconds(t, -60)]}, by: {h: truncate(ts, "1 minute")}).{h, n: count(value)}"#,
        &[(&[(1, 5, 0)], &[(1, 5, 0)]), (&[(2, 10, 0)], &[(1, 10, 0)])],
    );
}

#[test]
fn a_list_beside_a_bounded_part_of_it() {
    by_hand(
        "a.{o: id, t: ts, all: b[id = o], near: all[ts < add_seconds(t, 5)]}.{o, n: count(all), m: count(near)}",
        &[(&[(1, 0, 0)], &[(1, 1, 0)]), (&[(2, 10, 0)], &[(2, 11, 0)]), (&[], &[(1, 12, 0)])],
    );
}

#[test]
fn its_own_log_repeated() {
    by_hand(
        "a.{o: id, all: a.id}",
        &[(&[(1, 0, 0)], &[]), (&[(2, 10, 0)], &[])],
    );
    by_hand(
        "s.{o: id, all: a.id}",
        &[(&[(1, 0, 0)], &[]), (&[(2, 10, 0)], &[])],
    );
}

#[test]
fn a_window_of_the_time_of_a_matched_row() {
    by_hand(
        r#"group(flatten(a.{o: v, t: ts, m: a[id = o and ts <= t and ts > add_seconds(t, -100)]}.m), by: {h: truncate(ts, "10 seconds")}).{h, n: count(value)}"#,
        &[
            (&[(1, 0, 1)], &[]),
            (&[(2, 20, 1)], &[]),
            (&[(3, 40, 1)], &[]),
        ],
    );
}

#[test]
fn lists_flattened_twice() {
    let steps: &[(&[(i64, i64, i64)], &[(i64, i64, i64)])] =
        &[(&[(1, 0, 1), (2, 1, 1)], &[]), (&[(3, 70, 1)], &[])];
    by_hand(
        r#"flatten(flatten(group(a, by: {h: truncate(ts, "1 minute")}).(value.{id, x: xs.{x: it}})).x)"#,
        steps,
    );
    by_hand(
        r#"flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "10 seconds").value.{id, v}))"#,
        steps,
    );
}

#[test]
fn a_row_in_no_window() {
    by_hand(
        r#"group(flatten(a.(windows(ts, "10 seconds", "1 minute").{w: it})), by: {w}).{w, n: count(value)}"#,
        &[
            (&[(1, 20, 1)], &[]),
            (&[(2, 60, 1)], &[]),
            (&[(3, 80, 1)], &[]),
            (&[(4, 81, 1)], &[]),
        ],
    );
}

// --- Kept current, by hand ---------------------------------------------------------

/// One step's rows of `a`: (partition, id, time, v, d).
type Rows_<'t> = &'t [(usize, i64, i64, i64, (i128, u32))];

/// `query` over `a`, of so many partitions, compared after each step; `load`:
/// made anew from its save after each.
fn step_by_step(
    query: &str,
    parts: i64,
    load: bool,
    steps: &[Rows_],
) -> std::result::Result<(), String> {
    stepped(query, parts, (load, false), steps)
}

/// And `whole`: the view is asked for its whole value too.
fn stepped(
    query: &str,
    parts: i64,
    (load, whole): (bool, bool),
    steps: &[Rows_],
) -> std::result::Result<(), String> {
    let mut world = World::new(&[("a", Kind_::Log { parts, late: 1000 }), ("s", Kind_::Still)]);
    let built = world.build(query)?;
    let options = ViewOptions {
        whole,
        moves: None,
        every_node: false,
    };
    let new = |world: &World| View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let mut view = new(&world);
    view.note_changes();
    let source = view.sources().find(|s| name_of(s) == "a").unwrap().id;
    let mut saved = Saved::new();
    let mut result = Held::Value(Value::Null);
    for (step, rows) in steps.iter().enumerate() {
        let sent = rows.iter().map(|&(part, id, secs, v, d)| {
            let Value::Struct(mut fields) = plain(id, secs, v) else {
                unreachable!()
            };
            fields[4] = decimal(d.0, d.1);
            (part, Value::Struct(fields))
        });
        let mut changes = world.holds[0].append(sent.collect());
        if step == 0 && changes.is_empty() {
            changes.push(TableChange::Append {
                part: 0,
                rows: Vec::new(),
            });
        }
        let changes = changes
            .into_iter()
            .map(|c| (source, SourceChange::Table(c)))
            .collect();
        let took = catch_unwind(AssertUnwindSafe(|| view.step(changes)));
        let given = took.map_err(|panic| {
            let text = panic.downcast_ref::<String>().cloned();
            let text = text.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            format!("step {step} panics: {}", text.unwrap_or_default())
        })?;
        let given = given.map_err(|e| e.0)?;
        if let Some(change) = &given.change {
            result = apply(&result, change).map_err(|e| e.to_string())?;
        }
        let single = world.single(&built);
        let fine = match (&single, &given.error) {
            (Ok(single), None) => same(&result.to_value(), single),
            (Err(_), Some(_)) => true,
            _ => false,
        };
        if !fine {
            return Err(format!(
                "step {step}: view {} {:?}, single {:?}",
                shown(&result.to_value()),
                given.error,
                single.map(|v| shown(&v))
            ));
        }
        if load {
            save(&mut saved, view.changes());
            view = new(&world);
            view.load(stored(&saved)).unwrap();
            view.note_changes();
        }
    }
    Ok(())
}

const ONE: (i128, u32) = (1, 0);

#[test]
fn a_batch_of_two_partitions_out_of_order() {
    let steps: &[Rows_] = &[&[
        (1, 1, 0, 7, (10, 1)),
        (0, 2, 0, 8, ONE),
        (0, 3, 0, 7, (100, 2)),
    ]];
    let took = step_by_step("group(a, by: {v}).{v, n: count(value)}", 2, false, steps);
    assert_eq!(took, Ok(()));
    let took = step_by_step("group(a, by: {d}).{d, n: count(value)}", 2, false, steps);
    assert_eq!(took, Ok(()));
}

#[test]
fn rows_after_a_single_one_that_is_an_error() {
    let steps: &[Rows_] = &[
        &[(0, 1, 0, 1, ONE), (0, 2, 0, 2, ONE)],
        &[(0, 3, 0, 0, ONE)],
        &[(0, 4, 0, 1, ONE), (0, 5, 0, 2, ONE)],
    ];
    for query in ["a[10 // v != 3].id", "sum(a[10 // v != 3].v)"] {
        assert_eq!(step_by_step(query, 1, false, steps), Ok(()), "{query}");
    }
}

#[test]
fn an_error_the_result_does_not_show_after_a_restart() {
    let steps: &[Rows_] = &[&[(0, 1, 0, 0, ONE)], &[(0, 2, 0, 2, ONE)]];
    let query = "count(group(a, by: {}).{x: any(value[10 // v != 3].(v = 1))})";
    assert_eq!(step_by_step(query, 1, false, steps), Ok(()));
    assert_eq!(step_by_step(query, 1, true, steps), Ok(()));
}

#[test]
fn the_first_error_beside_a_count_per_row() {
    let steps: &[Rows_] = &[
        &[(0, 1, 0, 2, ONE)],
        &[(0, 2, 0, 1, ONE), (0, 3, 0, 0, ONE)],
    ];
    let mut wrong = Vec::new();
    for query in [
        "group(a[(10 // v) > 1], by: {id}).{id, n: sum(value[count(xs) = 1].v)}",
        "{x: sum(a[count(xs) = 1][(10 // v) > 1].v), y: sort(a.d)}",
        "group(a[(10 // v) > 1], by: {id}).{id, n: count(value[count(xs) = 1])}",
        "group(a[(10 // v) > 1].{id, n: count(xs)}, by: {id}).{id, n: sum(value.n)}",
        "{x: count(a[count(xs) = 1][(10 // v) > 1]), y: a.id}",
    ] {
        for how in [(false, false), (true, false), (false, true), (true, true)] {
            if let Err(e) = stepped(query, 1, how, steps) {
                wrong.push(format!("{query} (load, whole) {how:?}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_filter_inside_a_group_and_equal_decimals() {
    // 1.0 of the partition 1, its row the second of its group, then 1 of the
    // partition 0, which is before it.
    let steps: &[Rows_] = &[
        &[(0, 0, 0, 7, (9, 0)), (1, 5, 0, 7, (10, 1))],
        &[(0, 6, 0, 7, ONE), (0, 7, 0, 8, ONE)],
    ];
    let took = step_by_step(
        "group(a, by: {v}).{v, m: max(value[id > 4].d)}",
        2,
        false,
        steps,
    );
    // `id > 4` is no equality, so it keeps an order and takes no columns.
    assert_eq!(took, Ok(()));
    let took = step_by_step(
        "group(a, by: {v}).{v, m: max(value[id != 0].d)}",
        2,
        false,
        steps,
    );
    assert_eq!(took, Ok(()));
}

#[test]
fn distinct_of_a_session() {
    let steps: &[Rows_] = &[
        &[(0, 1, 0, 1, ONE), (0, 2, 1, 1, ONE)],
        &[(0, 3, 2, 2, ONE)],
    ];
    for query in [
        "sessions(a, at: ts, gap: \"5 seconds\").{start, x: distinct(value.v)}",
        "sessions(a, at: ts, gap: \"5 seconds\").{start, x: union_all(value.v, value.id)}",
    ] {
        assert_eq!(step_by_step(query, 1, false, steps), Ok(()), "{query}");
    }
}

#[test]
fn sessions_of_a_key_written_in_two_ways() {
    by_hand(
        r#"flatten(group(a, by: {d}).(sessions(value, at: ts, gap: "5 seconds").{d, start, n: count(value)}))"#,
        &[
            (&[(1, 0, 7)], &[]),
            (&[(2, 3, 7), (4, 30, 7)], &[]),
            (&[(6, 50, 7)], &[]),
        ],
    );
}

#[test]
fn sessions_of_sessions() {
    by_hand(
        r#"flatten(group(flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end})), by: {v}).(sessions(value, at: end, gap: "15 seconds").{v, start, end, n: count(value)}))"#,
        &[
            (&[(1, 0, 1)], &[]),
            (&[(2, 10, 1)], &[]),
            (&[(3, 50, 1)], &[]),
        ],
    );
}

#[test]
fn groups_of_sessions() {
    by_hand(
        r#"flatten(group(flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end})), by: {v}).{x: value}.x)"#,
        &[(&[(1, 0, 1)], &[]), (&[(2, 10, 1)], &[])],
    );
}

#[test]
fn sessions_beside_rows_of_the_same_log() {
    by_hand(
        r#"flatten(group(a, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end})).{o: v, t: start, near: a[id = o and ts < add_seconds(t, 60)].id}"#,
        &[
            (&[(1, 0, 1)], &[]),
            (&[(2, 10, 1)], &[]),
            (&[(1, 50, 2)], &[]),
        ],
    );
}

/// A row that makes the inner list of its group an error goes to another group,
/// which takes the place of the one that is gone.
#[test]
fn an_error_that_moves_to_another_group() {
    let kinds = [("u", Kind_::Table)];
    let mut world = World::new(&kinds);
    let query = "flatten(group(u, by: {v}).(value[10 // id > 1].{id}))";
    let built = world.build(query).unwrap();
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let source = view.sources().next().unwrap().id;
    let mut result = Held::Value(Value::Null);
    let steps = [
        vec![RowChange::Insert(plain(0, 0, 2))],
        vec![RowChange::Update {
            before: Some(plain(0, 0, 2)),
            after: plain(0, 0, 1),
            unchanged: Vec::new(),
        }],
        vec![RowChange::Insert(plain(4, 0, 3))],
    ];
    for (step, rows) in steps.into_iter().enumerate() {
        for change in &rows {
            let (RowChange::Insert(row) | RowChange::Update { after: row, .. }) = change else {
                unreachable!()
            };
            let Value::Struct(fields) = row else {
                unreachable!()
            };
            world.holds[0]
                .rows
                .insert(Id::of_value(&fields[0]), row.clone());
        }
        let given = view
            .step(vec![(source, SourceChange::Table(TableChange::Rows(rows)))])
            .unwrap();
        if let Some(change) = &given.change {
            result = apply(&result, change).unwrap();
        }
        let single = world.single(&built);
        assert_eq!(
            given.error.is_some(),
            single.is_err(),
            "step {step}: single {single:?}"
        );
        if let Ok(single) = single {
            assert_eq!(result.to_value(), single, "step {step}");
        }
    }
}
```
