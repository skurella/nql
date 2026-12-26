# Review of the engine design, before it is built

Of [STREAMING_ENGINE.md](../STREAMING_ENGINE.md) and [STREAMING_PLAN.md](../STREAMING_PLAN.md) at 35ba15e. "Ran" means
run with `target/debug/nq`; what the engine would do is walked by hand from the text, since it does not exist yet.
Points that [ivm.md](ivm.md) and [streaming.md](streaming.md) already make are only referred to.

Data used throughout:

```
c  [{id: 1, name: "Ann", orders: [{oid: 10, total: 5, lines: [1, 2]}, {oid: 11, total: 7, lines: []}]},
    {id: 2, name: "Bob", orders: []},
    {id: 3, name: "Cy",  orders: [{oid: 12, total: 5, lines: [3]}]}]
o  [{id: 1, cid: 1, total: 5, status: "open"}, {id: 2, cid: 2, total: 7, status: "done"},
    {id: 3, cid: 1, total: 5, status: "done"}, {id: 4, cid: 3, total: 9, status: "open"}]
```

## Verdict

The core holds: ids per alignment, a tree-shaped change, a walk down `K`, Before and After as persistent versions.
The rules as written do not: five give a wrong or malformed change on ordinary queries (W1–W5), and the only
rewrite named, `Match`, is not the one that matters most (C1). Most of the wrong rules share one cause: each rule
composes its own `Insert`, `Remove` and `Update` from several inputs' changes. One shared emission step (T1) removes
that class. Build the default rule and that step first, then few rules; see [area 8](#area-8-is-something-simpler-enough).

## Wrong

**W1. A list replaced as a whole reaches rules that only know entries.**
`c.{id, m: group(sort(orders, by: {k: desc(total)})[0].lines.{v: it}, by: {v})}` (ran).
- *Change*: order 10 of customer 1 gets `total: 9`. The first order was 11 and is now 10, so `[0]` gives `Set`, and
  `group` gets a `Set` for the very list it groups, at the path of customer 1.
- *The rules*: the walk's reset covers lists at the axes of `K`. Here `K` is `(A,)`, the walk is at `d = 0`, and calls
  `update`; the group rule says "for each id in either change", and there are none. The plan's fallback ("computed
  again for the touched row of `K`") gives the right output but leaves the group's table describing order 11's lines.
  The next change to a line then reads a stale table.
- The same gap: `Filter`, `GroupBy`, `Aggregate`, `Flatten` (an inner list from null to a list), `Match` and `Lift`
  (the donor's axes past `zip_depth`), `Sort`, `Slice`, `Distinct`, and `union_all(a, b)` when `a` becomes null.
- *Text*: "At `d = 0`, if any input is a `Set` at a list level the rule works on, or is null or an error there now or
  was before, the walk calls `remove(p)`, then `insert(p)` on the inputs After, and gives `Set`. `update` is only
  called with entries." Delete "makes a rule fall back to it" from the plan: recomputing is not a reset, since it does not rebuild tables.

**W2. `Match` gives two entries for one id when target and donor change together.** In a self-match, one row does this.
`o.{me: id, k: cid, sib: o[cid = k].id}` (ran: `[1,3]`, `[2]`, `[1,3]`, `[4]`).
- *Change*: order 1 moves from `cid: 1` to `cid: 2`.
- *The rules*, for donor 1: the target pass finds donor 1 under the old key 1 and gives `Remove 1`. The donor pass loses
  the old ones (`Remove 1`, `Remove 3`) and gains key 2's (`Insert 1`, `Insert 2`). Id 1 has three entries.
- *Right*: donor 1's list goes from `{1, 3}` to `{1, 2}`: `Remove 3`, `Insert 2`, `Update 1 {cid: 2}`.
- Which version of the donors the target pass reads is not said either. Donors that go are not mentioned at all, though
  they must leave the donor table, by their key before.
- *Text*: "The touched pairs are: each changed target row with the donors of its key before or after; each changed donor
  with the rows of its key before or after. For a pair, *was* is (target key Before = donor key Before, both there), *is*
  the same After. Not was, is: `Insert`. Was, not is: `Remove`. Both: the target's own entry, if any."

**W3. `Lift` writes under donors that go in the same step.** `c.{me: id, all: o}` (ran).
- *Change*, one step: customer 2 is removed and an order is inserted.
- *The rule*: "a change of the producer goes under every donor row there was", so customer 2 gets both the order's entry
  and `Remove`. A donor that is new would get the producer After, which already has the order.
- *Text*: "under every donor row that was there and still is". Also, "what is left of an update below is nothing" must
  keep the donor's *place*, or a moved donor stays where it was.

**W4. `Match` with an error in a key is not what the filter gives.** Three cases, the first two ran:

| Query | Executor | The error table |
| --- | --- | --- |
| `c.{me: id, sib: o[status::int = me and total > 100]}` | `sib: []` in each row: `and` is decided by `false` | an error in every row |
| `c.{me: name::int}.{n: count(o[total > 100][cid = me])}` | `n: 0` in each row: no row, no comparison | an error in every row; and once a row comes, the error must appear in every such donor |
| two float keys, both NaN | `=` is false | `ValueKey::matching` makes them equal, so they pair |

- [ivm.md](ivm.md) P14 has the fix: take a conjunct only if neither side can be an error. *Text to add*: "and neither
  side can be an error value; NaN is in neither table, as null is."

**W5. A recomputed list loses its ids, and another input still has them.**
`sort(o, by: {k: desc(total), id})` plans (ran):

```
%2 = desc %1 : int @ (A,)         %3 = field_access %0 "id" : int @ (A,)
%4 = struct {k: %2, id: %3} @ (A,)
```

- *The rule*: `desc` is an "`Apply` without a rule of its own": the kernel gives a plain list, whose ids are indexes.
  `%3` has the source's ids. The struct walks both by id: removing order 1 gives `Remove 1` in `%3`, but in `%2`
  updates at indexes 0–2 and `Remove 3`. The pair no longer lines up.
- `Cast` is the same: it keeps its operand's alignments, so it must keep its ids. Today nothing pairs a cast list with its operand,
  but the ids also carry identity: see C2 and C4.
- *Text*: "A node that keeps its operand's alignment keeps its ids. So `asc` and `desc` pass the change through; a cast
  without a conversion too, except where a null makes it an error; a cast with a conversion acts element by element (C2). Only a node that
  mints its axis may use indexes."

**W6. `distinct`, `union` and a group's key switch representative without saying so, and nested ids switch with it.**
`distinct(c.{me: id}.{t: o[cid = me].total}).{t, g: group(t.{v: it}, by: {v}).{v, n: count(value)}}` (ran).
- *Data*: add customer 4 with orders 8 and 9, both `total: 5`. Customers 1 and 4 both have `t: [5, 5]`, but the inner ids are
  `{1, 3}` and `{8, 9}`.
- *Change*: customer 1 goes.
- *The rule*: the element, which is the id, is still there; only its place changes. The inner `group` still holds members
  1 and 3, and a lookup After goes to customer 4's list, which has 8 and 9: "a row that is not there" panics.
- A group key with a list in it does the same (`group(c, by: {t: orders.total})`, ran).
- Without nesting it is still visible: `distinct([-0.0, 0.0])` shows `-0.0` (ran). Remove it, and the
  id is unchanged but the element shown must become `0.0`. A decimal's digits and the order of a dynamic object's keys do the same.
- *Text*: "The lists inside a `distinct` or `union` element and inside a group's key have indexes as ids: equal
  elements then have equal ids. When the representative changes and is not written the same, give `Set` for the element, or for the key."

**W7. `recurse` is not run again when only its body's sources change.**
`c.{me: id, r: recurse(id, n => o[cid = n].id)}` (ran). In the plan `o` is read only by nodes above the placeholder.
- *Change*: an order is inserted. `start` did not change, so no row of `K` is touched, and the rule ("for the touched
  rows of `K`") does nothing. *Right*: every row of `K` may change.
- The nodes above a placeholder must also be left out of the walk: they have no value between steps, and a lookup of one has no answer.
- *Text*: "Its inputs are `start`, `max_depth` and the nodes its bodies read that need no placeholder. A change of
  one of these touches the rows of `K` it is under where it starts with `K`, and every row otherwise. Nodes that need a placeholder have no rule."

**W8. A database's tables are links without a key, and the plan has them pushed down.** `customers.{id, name, n: count(orders)}` on
SQLite plans `%1 = link %0 "customers" [SELECT …]` over a `Scan` of one struct `{}`, and `%4 = link %1 "orders" [… count(*) …
GROUP BY nq_key]` (ran).
- By the text `%1` is "a computed link", whose "data does not change". `link.to` is empty, so it is not relational.
- *Text*: "A link with no `on` fields from a source of one struct is a source. The view is made from the plan *before*
  `push_down`; filters and fields may be offered to a source's feed separately."

**W9. Motion comes from the inputs only, but errors make a list be *replaced*.** `count(it[level::text = "error"])` over a growing log.
- The filter's input motion is "rows come at the end", so its output's is too, and nothing is kept. A line without a
  `level` turns the list into an error. The reset must then "`remove` every row there was", and nothing knows them: a
  lookup of a field that was not kept, which panics.
- For a source that can change, "when the last goes, `Set` from lookups" is a need for *every* field the consumers read,
  whenever a cast sits in a predicate, a key or a sort key. The Need rules do not say it.
- *Text*: two motions, not one. "*Replaced*: the list may become null, an error or another list, and come back. *Fails for good*: an
  error over rows that only come, which never goes." The second drops all state below and needs no lookups. The first
  adds a need for the whole input After. Each rule adds its own errors to what its inputs can do.

**W10. `View::value()` and `explain`'s "kept: nothing" exclude each other.** `value()` is "the whole result now, by
lookups". Over a log, `it.{ts, msg}` keeps no rows, so there is none.
- [Section 6](../STREAMING_ENGINE.md#6-the-test) compares against `value()` in the runs "with needs on", which would panic.
- *Text*: "`value()` is there only for a view made with `whole: true`, which is a need for the whole result." Test with
  `apply` alone when it is off.

**W11. Aggregates that differ from the executor.**
- `any` and `all` count "true, false, null", without errors. `any(["1"::int = 1, "x"::int = 1])` is `true`, and `any(["2"::int = 1,
  "x"::int = 1])` an error (both ran). They need the error count, and must not use the general error table, by which one error decides.
- The list of what can be an error leaves out the elements of `distinct` and `union` (`count(union(o.{x: status::int}, o.{x: 1}))` fails where
  `union_all` gives 8; both ran) and those of `join`.
- An `inf` or NaN cannot be subtracted: count `+inf`, `-inf` and NaN apart from the partial sums.
- **Decision for the owner**: exact float sums change the batch executor. `sum_float` adds left to right on purpose, to
  match Python. The brief says the batch executor defines the meaning, so this is a language change, not a detail of the engine.

**W12. Small ones.**
- *The first step.* "The first step inserts the rows as they are" gives no change to a literal or an empty source, so `{a: 1, n: count(o)}` over no orders
  never gets a value. *Text*: "The first step is `insert` of the one row of `K = ()` for every node."
- *Dynamic objects.* `Change::Object` has no place for a key. `{"a": 1, "c": 3}` to `{"a": 1, "b": 2, "c": 3}` applies as `a, c, b`,
  and `entries(d)` then gives another list than the executor. Give `Set` unless the new keys all come at the end and the rest keep their order.
- *A table with no key* has the row's values as its place, but a single run reads it in whatever order the database gives. Then "order
  included" does not hold. Either both sort such a table, or the test and the guide except it.

## Costly

**C1. Aggregates over a lifted list: n² state and n² work. The most important one.**
`o.{id, share: total / sum(o.total)}` and `o[(total = max(o.total)) ?? false]`. The builder lifts `o` to each row and
sums per row:

```
%4 = lift %3 to %0 zip_depth 0 depth 1 : {…} @ (A, A)
%6 = aggregate sum %5 : int @ (A,)
```

- *The rules*: `K = (A,)`, so there are n sums; for `max`, n ordered copies of n elements (at 4,000 rows, 16 million entries). One insert
  gives an entry under all n rows. For the second query the *result* changes by a row or two.
- The same holds for each constant subquery in a row: `c.{id, open: count(o[status = "open"])}`.
- The batch executor has the same problem. At 1,000, 2,000 and 4,000 rows the first query takes 0.3, 1.4 and 4.5 s;
  with the sum outside, `{t: sum(o.total)}.(o.{id, s: total / t})`, 0.01, 0.02 and 0.03 s (ran, under `count`, debug build).
- *Fix*: a rewrite, before `Match`: **a node whose inputs are all lifts to the same context, of values that do not
  depend on its rows, is computed once and lifted after.** `f(lift(x)) = lift(f(x))`, for field access, filter, group, aggregate, apply. It is sound for
  errors, except over a donor with no rows, where the value is not read anyway. This helps every single run too.

**C2. Casting a list: every line casts the whole file.** The plan's own second example,
`group(it, by: {level: level::text})` over `app.ndjson`, is **refused** (ran): "function 'group' takes no dynamic value; cast it, e.g.
`it::list(struct(id: int))`". Following that advice gives `%1 = cast %0 to list(struct(level: text))` at depth 0. By "anything else", each new line
casts all lines again, and all are kept.
- *Fix*: a cast with a conversion acts element by element, with a count of the elements that fail (for `::?`, null while it is not zero).
- The per-row form, `group(it.{level: level::text}, by: {level})`, is accepted and has no such cost: use it in the examples.

**C3. `Match` misses equalities people write.**
- With an optional side the type checker of this build demands `o[(cid = f) ?? false]` (ran), and the conjunct is then a `Coalesce`. See through `?? false`.
- `{m: max(o.total) ?? 0}.(o[total = m].id)` (ran): the target is not lifted, the scalar is. When `m` changes, all rows
  are tested to find a few. The same rule with `zip_depth = depth` (the donor is the row of `K`) is an index on `total`. Build it only where the analysis says the scalar changes.

**C4. Identity lost inside documents.**
- A nested list from JSON has indexes as ids. Removing the first of 1,000 orders changes 1,000 entries, moves every group
  member and gives wrong lineage. S2 rejects positions for this reason. *Fix*: a `key:` for nested lists in the source's options, and a diff that
  first pairs equal elements where there is none.
- An optional struct is read through `input!`, a `Cast` (`it.{z: addr.{n: count(tags)}}` with `addr` optional, ran). As a recomputed node it compares the
  whole struct at each change. With W5's text it passes the change through.

**C5. Slices.** "Compares the ids in the window before and after" costs the window: `xs[1:]` and `xs[:-1]` are O(n) per change, `sort(…)[0:1000]` 1,000.
With a tree that knows ranks, only the changed ids and those between the old and new bounds matter: O(d log n).

**C6. Row updates.** From a log that gives no `before` (Postgres without `REPLICA IDENTITY FULL`, a keyed topic) an update is `Set` of the row. Every
list nested in it is then reset below. So the session must keep that source's rows to compare, and "kept: nothing" is false for it. *Text*: "A feed that
gives no `before` needs its rows kept; `explain` says so."

**C7. Ranges.** "The last half minute", `clicks[ts > add_seconds(max(clicks.ts) ?? ts, -30)]` (plans; n² without C1), still tests every row at each new
maximum. *Fix*, later: an ordered index where a scalar is compared with a field of the row.

**Not a fault, but say so:** a changed scalar shown in every row; a moved outer row under `flatten`; a key with very many matches.

## Unclear

**U1. What a standing view does with an error.** One line without a `level` ends `nq --follow 'it[level::text = "error"].{ts, msg}'` for good
(ran, exit 3). On a view it is worse: the result *is* an error from then on, the replica cannot store it, and restarting meets the same line. The spec
has `step` return `Err`, and does not say whether the step took effect.
- *Text*: "A step whose result holds an error still takes effect; the view reports the error and gives no change. The
  replica keeps the last good value, marked stale, and its position. The next good step gives the change from
  *that* value, composed with `then`. Where the error fails for good (W9), the view stops, naming the row's id." A source option to set rows aside
  (`bad: skip`) is the user's way out, as for late rows.

**U2. Lookups of places.** Tables of `group`, `min`, `distinct`, `union`, `Match` and slices are keyed by the member's place, so an update, a move and a
removal need the place *before*. After a `sort` that is the sort key before, and so its source fields. Add it to "Looks up" and to the Need rules.
And the tables of `union` need the side in the place.

**U3. "Rows only come at the end"** does not hold for a topic of two partitions, whose place is `(partition, offset)`. For `group`, `min`, `[:b]` and
`distinct`, "rows only come, anywhere" is enough if the least place is kept. Say which rules need which.

**U4. The plan's section 1.** Beyond [streaming.md](streaming.md) 2.1–2.9, which I agree with (lateness per partition, an idle limit, a limit on times
ahead of the clock, refusing `lateness` where rows can change):
- *The output's form depends on the query.* `--follow` writes rows, or changes, by analysis. Adding a `count` changes what `| jq` gets. Let `-t` decide:
  rows by default, refused where rows change, naming `-t changes`.
- *One view per query.* `views:` is keyed by the query's name, so `per_minute` cannot go both to a file, final, and to Postgres, current. Allow
  `query:` in a view, and let `to:` name one of the existing `sinks:`.
- *Which columns are the target's key.* `customers.{name, spent: …}` into a table has ids that are not in its rows. Say it is refused, or how it is named.
- *A final view's file* has its rows in the order they became final, which is not the query's order.
- `orders[customer_id = c.id]` in section 4 is not NQL: in `c.{…}`, `c.id` is every id (refused, ran). It is `c.{me: id, x: orders[customer_id = me]}`.

## Taste

**T1. One place that writes entries.** Let a rule say which ids are *touched* and keep its tables; the engine asks, for each, whether the row was there (Before) and
is there (After), and writes `Insert`, `Remove`, or `Update` with the input's own change. W2 and W3 cannot then happen, a row that goes and comes back in one step is right by
construction, and `Filter`, `Match`, `Slice`, `Distinct`, `GroupBy` and `Lift` lose most of their text.

**T2. Test every node, with ids.** The test compares the root as values, so W5 and W6 can pass unseen. After each step, check for *each* node that `apply(before, change)` equals
its lookup After, ids and places included, and that inputs a node pairs have the same ids at the axes of `K`.

**T3. Leave Need for later.** Keep whole rows of any source that is looked up; the per-field tree saves memory only, and is the easiest part to get wrong.

## Area 8: is something simpler enough?

**(a) Shredding to flat keyed relations and DBSP's operators.** Closer than the plan says. Tables keyed by `path ++ …` *are* the shredded form, and unique ids are
weights of 0 and 1. What it would bring: known-correct rules for changes on both sides (W2) and one form of change. What it lacks: list order, a list that is
null or an error, and sharing source rows between nodes. Order alone puts a place column in every relation and a move in every operator. I would not switch, but
take its `Match` (Δtarget with donors Before, then target After with Δdonors) as the reference.

**(b) Running the affected top-level rows again with the executor, and comparing.** For the plan's main database query it is enough, and correct almost by construction.
It needs three things: which top-level rows are affected (the same two indexes as `Match`), the executor given only those rows (`with_known` on the scan, and an index for the
filter), and `diff`.

| Query | (b) | The rules |
| --- | --- | --- |
| `customers.{id, name, spent: sum(orders.total)}` over a database | good: that customer's orders | slightly better |
| the same with nested lists, `sort`, `[0:3]`, `recurse`, `join` inside the row | good: everything works from the first day | several rules |
| `group(o, by: {cid}).{cid, t: sum(value.total)}`, small groups, rows kept | good: the group is the unit | better |
| `group(log.{level: level::text}, by: {level}).{level, n: count(value)}` | **no**: a few groups with all rows; each line reads its whole group, and all lines are kept | one number per group |
| per-minute windows, `final` | **no**: keeps the rows of open windows, not a number | one number per window |
| `sum(o.total)`, `sort(…)[0:10]`, `distinct`, any query with no top-level row to be the unit | **no**: the whole query | O(log n) |
| a large document changed in one place | **no**: the document | the path |
| `o.{id, share: total / sum(o.total)}` | the whole result, which does change | the same, after C1 |

So (b) gives most of the value for *database views of one row per entity*, I estimate at a quarter of the work rather than a tenth, since `Match` and ids are needed anyway.
It gives little for logs, totals and windows, which are half of the plan's examples and all of its "nothing is kept" claim.

**Recommendation.** Do both, in this order, since "anything else" already *is* (b), per node and per row of `K`:
1. W1's reset, the default rule and T1's emission, with the test of T2. Every query is then right.
2. The rewrite of C1, then pointwise nodes, `Lift`, `Filter`, `Match`, `GroupBy`, `count`, `sum`, `Flatten`. This covers every example of the plan.
3. Measure. Only then `min`/`max`, `sort` with slices, `distinct`, errors that come and go without a reset, and Need.

Until step 3, an error in a list may simply put that row of `K` on the default rule while it lasts.

## Areas tried and found sound

- **1, for nodes that pair inputs.** Every node with several inputs pairs them through the scope's frames, so both sides come from the same minting node. The regrouping
  lift (`c.{y: orders, w: c.{o: y.oid, i: orders.oid}}`, ran) puts two different lists at `(A, A, B)`, but every node that reads both walks only
  `(A, A)`. List literals, a group's `value`, nested fields, `single` and `[i]` are fine once W1 handles their `Set`. The exceptions are W5 and W6. A rewrite must keep to this too: T2 checks it.
- **2.** Places are unique at every node, given unique ids at the sources. Tuples as one component make paths split and compare correctly, `flatten` over three or more axes
  included. Sort ties, a sort of a sort, `distinct` after a sort and slices of sorted lists all follow from "then the place it had". A group whose first member changes, and
  a member that changes group and value in one step, are right (apart from the key shown, W6).
- **3**, for `Filter` with input and predicate both changing, and for nested removals: a table keyed by path drops them as a range. Node order makes After whole. The exceptions are W2, W3 and U2.
- **4**, at the axes of `K`: remove, then insert from After, is right in every rule, nested resets included. The gap is only W1.
- **7, shared nodes.** No exponential work, as functions and aggregates are remembered for the step ([ivm.md](ivm.md) P4). Lists built by `Filter`, `Lift` and `Match` lookups should be remembered too.
