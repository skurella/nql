# Alignment identity: design and future work

This note records why alignments need an identity, what the owner has
decided, and the work that remains, in order. The terms are those of
[cardinality.md](cardinality.md), [scope.md](scope.md) and
[lqp.md](lqp.md). An alignment's minter is defined in cardinality.md's
"Alignment". A *representative* is introduced under "Decisions".

## The property

The owner's rule: **if two values have the same cardinality, they have
the same number of elements at each axis, under each row of the axes
before it.** Then a pointwise operation between them, pairing two lists
element by element in each row, is well defined, whether or not the
language offers one (today an operator between two lists is a type
error). The rule matters for two reasons:
- a rewrite can rely on equal cardinalities meaning equal shapes;
- Matlab-like pointwise operations between two lists can come back.

## How it breaks today

An axis's lists are normally owned by the axis just before it. In
`degrees.years`, at `(A, B)`, there is one years list per degree row. The
**owning axis** of an axis is the earlier axis whose rows its lists
belong to. The rule breaks in two ways.

**1. A lift that regroups.** This is a lift with `0 < zip_depth <
len(donor)` whose producer has an axis at position `zip_depth`. That axis
stays owned by axis `zip_depth − 1`, not by the axis just before it in the
output. With the test catalog:

```
degrees.{y: years, w: degrees.{o: y.year, i: years.year}}
type: {…, w: {o: int @ (B,), i: int @ (B,)} @ (A,)} @ (A,)
```

`o` and `i` are both at effective cardinality `(A, A, B)`, but:
- `o` holds the outer degree's years (`y` is lifted with `zip_depth` 1);
- `i` holds the inner degree's years.

For the outer MSc row and an inner MEng row, `o = []` while `i = [1, 2]`.

**2. Dropping an axis while keeping the element's nested lists.** This is
`single(x)` and row access `xs[i]`, neither on main yet.
`single(degrees[name = "MEng…"]).years` and
`single(degrees[name = "BEng…"]).years` would both be at `(B,)`. Each
nested list field's first axis loses its owning axis, and which row it
came from is decided at runtime.

A check over every query in `python/tests/queries.py` found no other way.
It compared the shapes of all nodes with equal cardinality.

## Decisions

- Alignments serve:
  - the node checks;
  - display;
  - optimizer rewrites;
  - facts attached to a list (row counts, order).

  Keeping them as a mere record of where a list came from, identifying
  nothing, was rejected.
- An alignment is identified by the node that minted it and what it was
  minted as. Today a minted alignment records both (see cardinality.md),
  and alignments still compare by object identity.
- A rewrite may merge two alignments, but only when it proves the two
  nodes give the same rows in the same order. Each alignment has a
  *representative*, at first itself. Merging two alignments makes them
  share one, and two alignments are the same when their representatives
  are (a union-find). `union` and `unify` (which merges two types'
  alignments position by position) exist on branch
  `alignment-representatives`. They land with the first change that calls
  them (see "Representatives" below).
- **Rejected: recording each axis's owning axis in the cardinality.** That
  fixes a lift that regroups without new alignments, but not `single` or
  row access: no position can name "the row `single` picked". It also
  changes the shape of `Cardinality` everywhere, and the plan already
  shows the regrouping through the `LiftNode`.
- **Not yet: sharing equal nodes.** On main a node stands for one place in
  the query, which the source spans, playground hover and plan graph rely
  on.

## Future work, in order

### Lifts and dropped axes mint fresh alignments

- **A lift that regroups** mints a fresh alignment for the producer's axis
  at `zip_depth`:
  `output = donor ++ (fresh,) ++ producer[zip_depth+1:]`. The lift claims
  it as its rows.
- **`single` and row access** mint a fresh alignment for the first axis of
  each nested list field of the element they return.
- **Deeper axes need nothing new.** Once an axis is fresh, the axes under
  it can only come from this node.

A prototype on main before #92, branch `lift-mints-fresh-alignment`, did
the lift part. No value changed, and two result types and 13 plan texts
changed: a new letter appeared where a lift used to reuse one. It also
added a test checking that, for every query, nodes with equal
cardinality produce values of equal shape. That test should land with
this work.

This work is enough for the property: equal cardinality then implies
equal shape. The converse does not hold yet: the same filter written
twice still gets two alignments.

### Per-node type rules

A rewrite builds nodes the builder never saw, so each node kind needs a
function giving its type from its inputs. Today that logic is mixed with
error checking in `lqp/builder.py` and in each function's `build`
(`python/nql/functions/declarations.py`). The optimizer spike built such
constructors and recommended them (`docs/optimizer-spike.md` on branch
`optimizer-analysis`).

### Sharing equal nodes, and pointwise operations between lists

Nodes would be created through a table keyed by (kind, inputs,
parameters), so that equal expressions are one node and have one
alignment. Then **the same expression gives the same cardinality.**
Pointwise operations between two lists need this:

| Query (`xs` a nested list, `+` pointwise between two lists) | Without sharing | With sharing |
|---|---|---|
| `t.a[0].xs + t.a[0].xs` | rejected: each `[0]` mints | allowed |
| `t.a[x > 0].x + t.a[x > 0].y` | rejected: two filters | allowed |
| `t.a[0].xs + t.a[1].xs` | rejected | rejected (correct) |
| `degrees.{y: years, w: degrees.{o: y.year, i: years.year}}`, `o + i` | rejected | rejected (correct) |

`t.a[0] + t.b[0]` over lists of scalars needs neither: both sides land at
the same cardinality.

Equality is by expression, so `x[p][q]` and `x[q][p]` get different
alignments unless a rewrite merges them. That is conservative: it can
reject a query, never accept a wrong one.

The source span table must then allow one node to stand for several
places in the query. Sharing while building needs no merging: equal
expressions simply become one node. The same holds for repeated
references to an outer list through a lift that regroups. `xs * xs`
inside such a context lifts `xs` twice, so the two lifts must be one node,
or each mints its own alignment and the product is rejected.

A pointwise operation between two different lists, such as
`xs * xs + ys * ys` with `xs` and `ys` two `float` lists, also needs a
language rule that accepts operands at the same cardinality (today such
an operator is a type error). With that rule, and without sharing or
merging, it works when both lists come from the same source: `points.x * points.x + points.y * points.y` is at `points`'
alignment on both sides. Two lists from different sources can't be
proved to have the same length. Pairing them needs a construct that
checks their lengths when the query runs, which is a language decision.

### Representatives

`union` and `unify` (branch `alignment-representatives`) land when a
change first needs to make two different nodes' alignments the same:
sharing equal nodes as a pass after building, or the first rewrite.

### Rewrites

A rewrite that replaces a minting node builds a new node, which mints
fresh alignments; it cannot reuse the old node's output type. The rewrite
then calls `unify(old type, new type)` once it has proved that the two
nodes give the same rows in the same order. Merges cannot be undone: a
rewrite that is tried and discarded must not merge. A merge can change
which alignment is the representative, and with it the letter a
`TypeFormatter` shows. So format a plan after rewriting, not during it.

#### Worked example (test catalog)

`results`:

| # | student_name | course_title | grade |
|---|---|---|---|
| 0 | Ada | Signals and Systems | 91 |
| 1 | Grace | Information Theory | 88 |
| 2 | Katherine | VLSI Design | 94 |
| 3 | Ada | Information Theory | 89 |

```
group(results, by: {course_title})[course_title = "Information Theory"]
  .{course_title, n: count(value)}
```

Result: `[{course_title: "Information Theory", n: 2}]`. The plan on main
(`%7` and `%12` abbreviated):

```
%0 = scan 'results' : {student_name: text, course_title: text, grade: int} @ (A,)
%1 = field_access %0 "course_title" : text @ (A,)
%2 = projection from %0 {course_title: %1} : {course_title: text} @ (A,)
%3 = group %0 by %2 : {key: {course_title: text}, value: {student_name: text, grade: int} @ (C,)} @ (B,)
%4 = field_access %3 "key" : {course_title: text} @ (B,)
%5 = field_access %4 "course_title" : text @ (B,)
%6 = field_access %3 "value" : {student_name: text, grade: int} @ (B, C)
%7 = projection from %3 {course_title: %5, value: %6} : {course_title: text, value: {…} @ (C,)} @ (B,)
%8 = field_access %7 "course_title" : text @ (B,)
%9 = literal 'Information Theory' : text
%10 = lift %9 to %7 zip_depth 0 : text @ (B,)
%11 = binary_expr = %8 %10 : bool @ (B,)
%12 = filter %7 by %11 : {course_title: text, value: {…} @ (C,)} @ (D,)
%13 = field_access %12 "course_title" : text @ (D,)
%14 = field_access %12 "value" : {student_name: text, grade: int} @ (D, C)
%15 = aggregate count %14 : int @ (D,)
%16 = projection from %12 {course_title: %13, n: %15} : {course_title: text, n: int} @ (D,)
```

| Alignment | Minted by, as | Meaning | In this data |
|---|---|---|---|
| A | catalog | rows of `results` | 4 rows |
| B | `%3`, groups | the groups | S&S, IT, VLSI |
| C | `%3`, value | each group's rows | `[0]`, `[1, 3]`, `[2]` |
| D | `%12`, rows | the groups the filter keeps | IT |

C stays under D in `%14`: the filter doesn't touch lists inside a row.
Every value at `(D, C)` comes through `%12`, so the property holds.

**The rewrite: filter before grouping.**

```
group(results, by: {course_title})[course_title = "Information Theory"]
   ⟶  group(results[course_title = "Information Theory"], by: {course_title})
```

It is sound because the predicate reads only the key. Group order is the
order in which each key first appears, and removing whole groups doesn't
reorder the rest. Each group keeps its rows, in input order.

1. **Build the new form:**
   - `%20 = lift %9 to %0 zip_depth 0 : text @ (A,)`
   - `%21 = binary_expr = %1 %20 : bool @ (A,)`
   - `%22 = filter %0 by %21 : … @ (E,)`. E is minted by `%22` as rows:
     rows 1 and 3.
   - The key projection over `%22` follows, then
     `%23 = group … : {key…, value… @ (G,)} @ (F,)`, minting F (groups)
     and G (value). Then the projection to `{course_title, value}`,
     `%24 : … @ (F,)`.

   `%1` and `%9` are reused.
2. **Unify.** `%12`'s type is `{course_title, value: … @ (C,)} @ (D,)`,
   and `%24`'s is `{course_title, value: … @ (G,)} @ (F,)`.
   `unify(type of %12, type of %24)` merges D with F, and C with G. E
   merges with nothing: it is a different list (2 rows, not 4). Unifying
   the types position by position means a rewrite cannot forget the
   nested `value` alignment.
3. **Replace `%12` in its consumers.** `%13`, `%14` and `%16` are rebuilt
   over `%24`. Their types now say F where they said D; through the
   representatives they compare equal. A consumer that was not rebuilt
   still compares equal to the rebuilt ones.
4. **What's left.** `%3`–`%12` become unreachable. D and C live on as
   representatives, so an alignment is an identity: its minter need not be
   in the plan. The minter reference keeps the replaced nodes in memory for
   as long as a type mentions D or C.

#### Rewriting one plan in place, or an e-graph

There are two ways to drive rewrites, and both use the same alignments,
representatives and `unify`.

- **Rewriting one plan in place.** As in the example: each rewrite replaces a node,
  rebuilds above it and merges alignments.
- **An e-graph.** The optimizer keeps *classes*: sets of nodes known to
  compute the same value, with inputs pointing to classes, not nodes.
  - A rewrite adds the new form to the old form's class instead of
    replacing it, and unifies the two types.
  - After a merge, nodes whose inputs became the same class merge too.
  - At the end, one node per class is chosen by a cost model.

| | Rewriting one plan in place | E-graph |
|---|---|---|
| Built on | representatives, `unify`, per-node type rules | the same, plus: the class structure, merging after merges, matching against classes, stopping limits, a cost model, and choosing a plan |
| Plans found | rule order is chosen by hand, and an early rewrite can block a better one | explores all forms and picks by cost. On generated queries the spike measured slightly fewer nodes (−19.9% vs −18.5%) but less work saved (−20.4% vs −25.1% with a tree-size cost); better on both for nested queries |
| Scaling (spike, CTE chains) | rules applied in constructors: 0.7 s at 35k nodes | saturation: 225 s at 8.7k nodes |
| Adding a node kind | the node, what it mints, its type rule, its checks | the same, plus its cost |
| Adding a rule | a function, with the soundness condition "same rows, same order" | the same, plus: valid in both directions, and must not blow up saturation |
| Debugging | one plan at each step, readable as the LQP text | needs tooling to inspect classes |

The executor and display see one plan either way. An e-graph can be added
later as an optimizer module, without changing alignments, the builder or
the executor. So the choice is left until the first rewrites are written.

## Open questions

- Does the language spec define any normalization, so that "the same
  expression" is well defined (for example `x[p][q]` against `x[q][p]`)?
- How do operations with unspecified order (a future `sort` with ties)
  mint? Two of them must not share an alignment unless their results are
  guaranteed equal.
- On branch `alignment-representatives`, an alignment not yet claimed
  counts as a catalog alignment for merging, so it never gets a
  representative other than itself. Should catalog alignments be marked
  explicitly instead?
- Merges are stored on the alignment objects, so they are global and
  can't be undone. The alternative is a table per optimization run, which
  every node check would need access to.
