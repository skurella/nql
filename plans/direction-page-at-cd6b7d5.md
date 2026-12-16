---
type: direction
title: "Sort and prefix (spike)"
summary: "A spike of `sort(x, by: {…})`, `desc` and `asc`, which mark a list to be sorted descending or ascending, and `prefix`: the semantics it implements, the decisions and the open questions."
date: "2026-12-05"
updates:
  - ../language/sort.md
  - ../language/ordering.md
  - ../language/prefix.md
---

# Sort and prefix (spike)

A spike of `sort(x, by: {…})`, the functions `desc` and `asc` that mark a
list to be sorted descending or ascending, and `prefix(x, of: v, into: {…})`. The web Language page
already shows them:

```nql
sort(transactions, by: ts) | prefix(it, of: amount, into: {running_total: sum(it)})
```

(With decision 21, that query becomes `sort(transactions, by: {ts}) | …`.)

This document records the semantics the spike implements, the decisions:
those the owner took (**Decided**) and those the spike took for the owner
to confirm. It also lists the questions still open. The spike's code is
not meant to be merged. Once the owner has confirmed or changed each
decision, it is re-done as ordinary PRs (see "After the spike").

## Example data

The spike adds a table `transactions` to its tests:

| ts | account | amount |
|----|---------|--------|
| 3  | A       | -30    |
| 1  | A       | 100    |
| 4  | B       | 20     |
| 2  | B       | 50     |
| 5  | A       | 20     |

As an NQL value, `transactions` is
`[{ts: 3, account: "A", amount: -30}, {ts: 1, account: "A", amount: 100},
{ts: 4, account: "B", amount: 20}, {ts: 2, account: "B", amount: 50},
{ts: 5, account: "A", amount: 20}]`.

- `sort(transactions, by: {ts}).ts` is `[1, 2, 3, 4, 5]`.
- `sort(transactions, by: {amount}).ts` is `[3, 4, 5, 2, 1]`.
- `sort(transactions, by: {a: desc(amount)}).ts` is `[1, 2, 4, 5, 3]`.
- `sort(transactions, by: {ts}) | prefix(it, of: amount, into: {running_total: sum(it)})`
  gives each transaction in `ts` order with `running_total` `100, 150, 120, 140, 160`.

## Semantics

### `sort`

`sort(x, by: {k1, k2})` reorders the immediate elements of `x` once per
row of the enclosing context `K`. The elements are on the first axis past
`K`, and are lists when `x` has more axes: `x : E @ (K…, A, R…)`. The
result is `E @ (K…, A', R…)`. Each element moves whole, a list as one
element. `A'` is a fresh alignment, because a sorted list no longer zips
pointwise with the unsorted one.

For now, `by:` is a struct (decision 21), evaluated once per immediate element of `x`, as the
body of `x.(…)` is: the element's fields are in scope by name, and `it` is
the element, a list when the elements are lists. Like `group`'s, the
struct may start with a binder, which names the element:
`by: {t => a: desc(t.amount)}`. Each of its fields is a
list over the elements of `x`: in `by: {account, a: desc(amount)}`, `account` is
`["A", "A", "B", "B", "A"]` and `a` is `[-30, 100, 20, 50, 20]`, marked
descending. `sort` orders the elements by the first field, then the
second, and so on, each in its list's direction. A computed field needs a
name, as in any struct literal. `by: amount` is an error, "'by:' must be
a struct, e.g. by: {amount}".

Without `by:`, the key is the element itself, in the direction of `x`'s
list: `sort(transactions.amount)` is `[-30, 20, 20, 50, 100]` and
`sort(desc(transactions.amount))` is `[100, 50, 20, 20, -30]`. A struct
element compares field by field: `sort(transactions).ts` is
`[1, 2, 3, 4, 5]`. A list is not orderable, so elements that are lists
need a `by:`. With `degrees.years.year` being `[[1, 2], [1, 2], []]`,
`sort(degrees.years, by: {n: count(it)}).year` is `[[], [1, 2], [1, 2]]`,
and `sort(degrees.years)` is an error, "sort key is not orderable".

The sort is stable: elements with equal keys keep their order in `x`.

### Direction

A **direction**, ascending or descending, belongs to a list: it says how
the list is to be sorted, not the order it is in. Every list is ascending
unless `desc` marked it.

- `desc(xs)` gives `xs` unchanged, its list marked descending, and
  `asc(xs)` gives it marked ascending. Each sets the direction, whatever it
  was: `desc(desc(xs))` is `desc(xs)`, and `asc(desc(xs))` is ascending.
  What this section says of `desc`'s argument holds for `asc`'s too.
- `xs` must be a list of orderable values that are not lists. `desc(1)` is
  an error: `1` is not a list. At top level, `desc(courses.lectures.week)`
  is an error: each element is one course's list of weeks. Inside
  `courses.(…)`, `desc(lectures.week)` marks each course's list.
- Inside a projection or a struct projection, such as `by:`, a value is
  one per row and, across the rows, a list: `desc(amount)` marks the list
  of the rows, the last axis of `K`. So `transactions.(desc(amount))` is
  `desc(transactions.amount)`, and `transactions.{a: desc(1)}`, whose `1`
  is lifted to each row, is accepted (the owner confirmed, Q18).
- Only `sort` reads a direction. Whatever gives back the list's own
  elements, possibly fewer of them, keeps it: a filter, `!` and `sort`
  itself; so does `single` for the lists of the element it picks, and a
  projection whose result is the element (`desc(xs).(it)`).
  `sort(desc(transactions.amount)[it > 0])` is `[100, 50, 20, 20]`.
- A value computed from the elements is a new list, so it is ascending:
  an operator's result (`desc(transactions.amount) * 2`, and
  `desc(amount) + 0` inside `by:`), a field's values
  (`desc(transactions).amount`, so `sort(desc(transactions), by: {ts})`
  sorts by `ts` ascending), and new structs (`desc(transactions).{ts}`).
  To sort by a computed value descending, mark the whole value:
  `by: {a: desc(amount + ts)}`. A field's own lists keep their direction.
- Whatever removes the list or concatenates lists drops it:
  `sum(desc(transactions.amount))` is `160 : int`, and `flatten` and a
  list literal give a new list.

The type text shows the mark in brackets after the axis's alignment:
`desc(transactions.amount)` is `int @ (A[desc],)` (decision 15).

### Orderable values

**The language** fixes which values are orderable and how they combine:

- ints, floats, text, bools and timestamps are orderable, and so are
  structs whose fields are all orderable. Lists are not;
- a struct compares field by field, in the order its fields are written,
  each ascending;
- null comes after every present value;
- descending reverses the whole ordering, so under `desc` null comes
  first.

**The type catalog** decides how present values of each primitive
compare. The spike's defaults: ints by value, text by code point (so `"Z"`
comes before `"a"`), `false` before `true`, timestamps as their text, and
NaN after every float, including infinity.

Collations, such as ignoring case in text, are left for later (decision
16): they may become a property of values rather than of lists.

### `prefix`

`prefix(x, of: v, into: {…})` gives, for each immediate element of `x`,
the element's fields followed by the fields of `into:`. `into:` is
evaluated once per element. In its scope the element's fields are names,
and `it` is the list of `of:` values from the first element up to and
including this one. `x` has exactly one axis past `K` and struct elements,
as `group`'s input does.

- `of:` is evaluated once per element, like the body of `x.(…)`. It must be one
  value per element. Its default is `it`, the element.
- `into:` is a struct, like `group`'s `into:`. If it is left out, it is
  `{value: it}`. When `of:` gives structs, their fields are also in scope
  in `into:`, as lists.
- An `into:` field named like an element field is an error ("duplicate
  field"), as `group` reports for a key field.

The output keeps `x`'s alignment. The result has one row per element of
`x`, in `x`'s order, so it zips pointwise with `x`.

## LQP

Three new nodes, declared like `GroupByNode` with checks of their own
invariants.

- **`SortNode(input, key)`.** `input` is at `(K…, A, R…)`, and `key` at
  `(K…, A)`: the `by:` struct, or `input` itself when `by:` is left
  out. The output has `input`'s element type at `(K…, A', R…)`, where `A'`
  is a fresh alignment minted as rows (`Minted.ROWS`) with `A`'s
  direction. The node holds the
  Python sort key for the key's values, built from the key's element
  type, the type catalog and each field's direction, as an
  `AggregateNode` holds its signature.
- **`DirectionNode(input, descending)`**, built by `desc` and `asc`. The
  output is `input`'s type with the last axis's direction set
  (`Axis.descending`, which takes no part in comparing axes); the executor
  passes the value through.
- **`PrefixNode(input)`.** `input` is the `of:` value at `(K…, A)`. The
  output is at `(K…, A, P)`, where `P` is fresh and minted as rows; row `i`
  holds the input's first `i + 1` values. `prefix`'s result is a
  `ProjectionNode` over `x`. Its fields are the element's fields, then
  `into:`'s fields; `into:` is applied with
  `call.apply_argument("into", to=x, it=prefix_node)`, as `group` does.

`sort` reads each `by:` field's direction from that field's LQP, at the
axis one past `K`. The type catalog gains `present_key(primitive)`, the
Python sort key for present values of a primitive; `kernels.sort_key` adds
the language's rules: null's place, structs field by field, and the
direction.

The builder gains one call method, for `sort`'s `by:` and `prefix`'s
`of:`: `call.apply_expression(name, to)`. It evaluates an argument once
per immediate element of `to`, in the scope `to.(…)` would have; a
parameter with an `example`, as `by:` has, must be given a struct.
Parameters that use it get a new scoping, `Scoping.ELEMENT`, and a new
default, `Default.ELEMENT` (`it`), which `sort` lowers itself to the
element.

## Decisions taken for the spike

Each decision is numbered. **Decided** marks one the owner confirmed; the
rest are assumptions for the owner to confirm or change. A decision that a
later one replaces keeps its number.

1. **Decided. Lists carry no "ordered" flag.** Every list has an order; `sort` sets
   it, and nothing checks it. The alternative was an `ordered` flag on the
   alignment, which indexing, slicing and `prefix` would require.
2. **Decided. Compound keys are structs.** `by: {a, d: desc(b)}`. As in
   any struct literal, a computed field needs a name.
3. *Replaced by decision 21.* (`by:` was any expression.)
4. **Decided. Orderable types and how they order**, as under "Orderable
   values": the sort is stable; null comes after every present value.
   Where NaN goes, how text and timestamps compare, and `false` before
   `true` are the type catalog's defaults, not language rules.
5. **Decided. `sort` takes any immediate elements, lists included**, as
   `.`, `[…]` and `count` do; a list moves whole. `by:` is evaluated once
   per element, `it` being the element: `sort(degrees.years, by: {n:
   count(it)})`. `by: {year}` there is an error ("field 'year' is a list"),
   since `year` is each degree's list of years.
6. **Decided. The sorted list gets a fresh alignment**, as a filter's
   does. Which kind it is minted as is an implementation choice: the
   spike reuses `Minted.ROWS`.
7. **Decided, for now. `desc` and `asc` are functions in the
   list-function catalog.** Each builds a `DirectionNode`.
8. *Replaced by decision 16.* (`desc<T>` was a wrapper type.)
9. **Decided. A failing key fails the sort there.** If a key is an error value, the
   sorted list of that row is that error, as for `group` (#144).
10. **Decided. Optional elements are sorted; optional lists are not
    supported yet.** A null element's key is null, which sorts after every
    present value: `sort(marks)` with `marks = [6, null, 8]` is
    `[6, 8, null]`. A list that may be null gives `UnsupportedError`.
    `prefix` still rejects optional elements, as `group` does.
11. **`prefix`'s output keeps `x`'s alignment.** (Deferred.)
12. **`prefix`'s `of:` defaults to `it`, and `into:` to `{value: it}`.**
    (Deferred.)
13. *Replaced by decision 19.*
14. **Decided. Named arguments still take no binders** (`by: s => {a:
    s.amount}` is a parse error). Binders in named arguments would apply to
    every function, so they are left out of the sort work.
15. **Decided (Q15). How sort and direction display.** The LQP text shows
    `sort %a by %b`, `prefix %a`, `desc %a` and `asc %a`. The type text
    shows a descending axis as `A[desc]` and an ascending one as plain `A`;
    the owner chose brackets because they generalize to collations, as in
    `text[Polish_CI_AS]`. A list that may be null as well is `A[desc]?`.
    A struct projection's type does not show the direction of a field
    that is one value per row (`transactions.{a: desc(amount)}` is
    `{a: int} @ (A,)`): it is on the node the field comes from. A field
    that holds a list shows that list's own direction:
    `{a: desc(transactions.amount)}` is `{a: int @ (A[desc],)}`. The plan graph gets kinds `sort`,
    `prefix`, `desc` and `asc`. The spike leaves the playground and web
    examples untouched; the PR adds the playground's labels, with
    screenshots.
16. **Decided. An ordering has a direction and a collation**; "ordering",
    "direction" and "collation" are the names. The owner then narrowed the
    work to the direction: collations are left out of the spike, and may
    later belong to values, such as two text literals compared to each
    other.
17. *Replaced by decision 22.* (The ordering was metadata on the element
    type.)
18. **Decided. `desc` and `asc` set the direction; they do not flip it.**
    `desc(desc(xs))` is `desc(xs)`, like SQL's `DESC`, and `asc(desc(xs))`
    is ascending. The owner asked for `asc` now, for symmetry.
19. *Removed with collations (decision 16).* (`collate` took a collation
    name as a text literal.)
20. *Replaced by decision 23.* (Operators reset or kept an element's
    ordering.)
21. **Decided, for now. `by:` takes only a struct, like `group`'s**, to
    keep the first PR simple. In the long run it takes anything orderable.
    Without `by:`, the key is the element, in the direction of the input
    list.
22. **Decided. A direction belongs to a list, and `desc` marks it** (the
    owner's model). It is stored on the list's axis (`Axis.descending`).
    `desc` takes a list of orderable values that are not lists: `desc(1)` and,
    at top level, `desc(courses.lectures.week)` are errors.
23. **Decided (Q19). Only `desc` and `asc` set a direction, and only
    `sort` reads it**, so `max(desc(transactions.amount))` is `100`, as
    `max(transactions.amount)` is. Whatever gives back the list's own
    elements, possibly fewer, keeps it (a filter, `!`, `sort`); whatever
    removes the list or makes a new one drops it (aggregates, `flatten`).
    The owner asked only that this be consistent.
24. **Decided. A value computed from a marked list is ascending.** The
    owner: operators drop the direction "for now - nothing becomes harder,
    the language is actually simpler to understand"; field access drops it
    too, as "re-adding later is cheap". So `desc(amount) + 0` and
    `0 + desc(amount)` sort the same way, and a `by:` field read from a
    marked input is ascending. A struct projection reads fields, so it
    drops the direction too (`desc(transactions).{ts}`), as the owner
    noted.
25. **Decided. `<` and `sort` share one order.** The type catalog says
    which primitives are ordered and how; `<`, `<=`, `>` and `>=` work on
    every ordered primitive (so `"Z" < "a"` and `false < true` are `true`),
    and `sort` uses the same order, adding null last and structs field by
    field. This lands first, as its own PR.
26. **Decided. Values compare only when they have the same type.** A
    struct type includes its field names, their types and their order, so
    two structs compare only when all three match. Structs of one type
    compare field by field, with `<` as with `sort`: one way to compare
    values.
27. **Decided. A comparison with a null operand gives null**, as every
    operator does. `sort` adds one rule of its own: null after every
    present value.
28. **Decided. Null fields in a struct comparison.** For `<`, `<=`, `>`
    and `>=`, the first field decides unless its two sides are equal, then
    the next; a null field reached before the result is decided gives null.
    For `=` and `!=`, a field that differs decides, wherever it is:
    `{a: null, b: 1} = {a: 6, b: 2}` is `false`, as
    `null = 6 and 1 = 2` is.

## Open questions

The owner deferred the `prefix` questions, to settle `sort` first:
decisions 11 and 12, and Q10, Q11, Q11b, Q12 and Q14.

- **Q10.** Should `prefix` be designed now, together with `sort`?
- **Q11.** In `into:`, should the element's fields be in scope, and `it`
  be the prefix list (decision 12)?
- **Q11b.** When `of:` gives structs, should their fields shadow the
  element's in `into:`, or should a clash be an error? `of:` defaults to the
  element, so by default every element field name in `into:` is the prefix
  list: `prefix(degrees, into: {c: count(modules)})` counts prefix rows.
- **Q12.** Which `prefix` errors: non-struct elements, a list of lists, an
  `into:` field that repeats an element field?
- **Q14.** Should `of:` be one value per element, or may it be a list per
  element?

## Validation

The spike's tests are in `python/tests/functions/test_sort_prefix_spike.py`.
They run on the university catalog plus `transactions`, and on the optional
catalog.

**Every example in this document gives the result stated.** Inside a
projection, the sort runs once per row of `K`:
`courses.(sort(lectures, by: {w: desc(week)}).week)` and
`courses.(sort(desc(lectures.week)))` are both
`[[3, 2, 1], [3, 2, 1], [3, 2, 1]]`. Inside `group`'s `into:`, it runs once
per group.

**Nulls and NaN.** On the optional catalog,
`people | sort(it, by: {age}).name` puts the person whose age is null last,
and `by: {a: desc(age)}` puts them first. A struct key that is null
(`by: {address}`) also goes last. NaN sorts after every float, including
infinity.

**Errors.** Each of these is an annotation error: `by:` that is not a
struct; an element that is a list, without `by:` (`sort(courses.lectures)`); an element
that is not orderable (`sort(courses)`: "field 'lectures' is a list"); a
single value per enclosing row; `desc(1)`; `desc` of a list of lists; `desc`
of values that are not orderable (each also for `asc`); and, for `prefix`, non-struct elements
and an `into:` field that repeats an element field.

**A failing key fails only where its result is needed.**
`xs | sort(it, by: {k: 10 // (it - 2)})` raises "division by zero", but
`{a: sort(transactions, by: {k: 1 // 0}), b: 2}.b` is `2`.

**No existing query changed.** `tools/querydiff.py compare origin/main
--generated 20000 --seed 1` ran 24,739 queries on `main` at #91. All 70
differences are queries from the spike's own tests that call `sort`,
`prefix`, `desc` or `asc`.

**Review.** A Fable review of the earlier version found one bug, now
fixed: a default argument the builder visits must be kept alive, or a
later default can reuse its `id` and trip "AST node built twice". The
reworked `desc` and struct `by:` have not been reviewed yet.

## After the spike

Once the decisions are confirmed, the work lands as ordinary PRs; their
order is proposed in the session.
