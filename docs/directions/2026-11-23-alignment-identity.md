---
type: direction
title: "Alignment identity"
summary: "Make equal cardinalities mean the same rows in the same order, so that rewrites and pointwise operations between lists can rely on alignments."
date: "2026-11-23"
updates:
  - ../implementation/alignments.md
  - ../implementation/lifts.md
  - ../implementation/operator-cardinality.md
  - ../implementation/lqp.md
  - ../language/operators.md
  - ../language/slices.md
---

# Alignment identity

This document describes what an alignment identifies, where that fails
today, and the planned work that closes the gaps and lets rewrites rely
on alignments. The terms are those of [cardinality](../implementation/cardinality.md),
[alignments](../implementation/alignments.md), [lifts](../implementation/lifts.md)
and [scope](../implementation/scope.md).

## Equal cardinality, same rows in the same order

**If two values have the same cardinality, then at each axis, under each
row of the axes before it, their lists hold elements for the same rows,
in the same order.** So they have the same number of elements, and the
i-th element of one belongs with the i-th element of the other. A
pointwise operation between them, pairing two lists element by element in
each row, is then well defined, whether or not the language offers one
(today an operator between two lists is a type error).

This guarantee is what lets:
- a rewrite rely on equal cardinalities meaning the same rows in the same
  order;
- the language offer pointwise operations between two lists (Matlab-like
  `xs * ys`).

## Where the guarantee fails today

An axis's lists are normally owned by the axis just before it. In
`degrees->{y: years->year}`, `years->year` is at `(A, B)`, and there is one
list per degree row. The **owning axis** of an axis is the earlier axis
whose rows its lists belong to. The guarantee fails in two ways.

**A lift that regroups.** This is a lift with
`0 < zip_depth < len(donor)` whose producer has an axis at position
`zip_depth`. That axis stays owned by axis `zip_depth − 1`, not by the
axis just before it in the output. With the university catalog (python/tests/catalogs.py):

```
degrees->{y: years, w: degrees->{o: y->year, i: years->year}}
type: {…, w: {o: int @ (B,), i: int @ (B,)} @ (A,)} @ (A,)
```

`o` and `i` are both at effective cardinality `(A, A, B)`, but:
- `o` holds the outer degree's years (`y` is lifted with `zip_depth` 1);
- `i` holds the inner degree's years.

For the outer MSc row and an inner MEng row, `o = []` while `i = [1, 2]`.

**Dropping an axis while keeping the element's nested lists.** This is
what row access `xs[i]` does (not implemented). Without fresh alignments,
`degrees[0].years` and `degrees[1].years` would both be at `(B,)`. Each
nested list field's first axis loses its owning axis, and which row it
came from is decided at runtime.

No other operator breaks the guarantee: comparing the shapes of all nodes
with equal cardinality, over every query in `python/tests/queries.py`,
finds only the regrouping lift.

## Planned work, in order

### Lifts and dropped axes mint fresh alignments

- **A lift that regroups** mints a fresh alignment for the producer's axis
  at `zip_depth`, as its rows:
  `output = donor ++ (fresh,) ++ producer[zip_depth+1:]`.
- **Row access** mints a fresh alignment for the first list on each path
  into the element it returns: the element's own first axis when it is a
  list, otherwise the first axis of each nested list field. Lists that
  shared an alignment share the fresh one.
- **Deeper axes need nothing new.** Once an axis is fresh, the axes under
  it can only come from this node.

A test checks the part of the guarantee that values show: for every
query, nodes with equal cardinality produce values of equal shape (the
same list lengths at every axis).

This step is enough for the guarantee. The converse does not hold yet: the
same filter written twice still gets two alignments.

### Per-node type rules

A rewrite builds nodes the builder never saw, so each node kind needs a
function giving its type from its inputs. Today that logic is mixed with
error checking in `lqp/builder.py` and in each function's `build`
(`python/nql/functions/declarations.py`).

### Sharing equal nodes

Nodes are created through a table keyed by (kind, inputs, parameters), so
that equal expressions are one node and have one alignment. Then **the
same expression gives the same cardinality.**

Equality is by expression, so `x[p][q]` and `x[q][p]` get different
alignments unless a rewrite merges them. That is conservative: it can
reject a query, never accept a wrong one.

The source span table must then allow one node to stand for several places
in the query. The same sharing covers repeated references to an outer list
through a lift that regroups: `xs * xs` inside such a context lifts `xs`
twice, so the two lifts must be one node, or each mints its own alignment
and the product is rejected.

### Pointwise operations between lists

Accepting an operator between two list operands at the same cardinality is
a language rule. What it then accepts depends on the sharing above:

| Query (`xs` a nested list, `+` pointwise between two lists) | Without sharing | With sharing |
|---|---|---|
| `t->(a[0].xs + a[0].xs)` | rejected: each `[0]` mints | accepted |
| `t->(a[x > 0]->x + a[x > 0]->y)` | rejected: two filters | accepted |
| `customers->orders->x + customers->orders->y` | rejected: each path joins the orders into a list of its own | accepted |
| `t->(a[0].xs + a[1].xs)` | rejected | rejected (correct) |
| `degrees->{y: years, w: degrees->{o: y->year, i: years->year}}`, `o + i` | rejected | rejected (correct) |

Fields read from one list need no sharing:
`points->x * points->x + points->y * points->y` is at `points`' alignment on
both sides, and `t->(a[0]) + t->(b[0])` over lists of scalars lands both sides at
the same cardinality. Two lists from different sources can't be proved to
have the same length; pairing them needs a construct that checks their
lengths when the query runs.

### Merging alignments

A rewrite may merge two alignments, but only when it proves the two nodes
give the same rows in the same order. Each alignment has a
*representative*, at first itself. Merging two alignments makes them share
one, and two alignments are the same when their representatives are (a
union-find). Since alignments are immutable, the representatives live in a
table owned by one optimization run, which the node checks consult.

`unify(kept, absorbed)` merges two types' alignments position by position,
through cardinalities and struct fields, and requires each pair of axes,
and the two elements, to agree on `optional`. It makes every check before
any merge. A catalog alignment is never merged under a minted one, and two
catalog alignments are never merged.

Merging lands with the first change that needs two different nodes'
alignments to be the same: sharing equal nodes as a pass after building,
or the first rewrite.

### Rewrites

A rewrite that replaces a minting node builds a new node, which mints
fresh alignments; it cannot reuse the old node's output type. Once it has
proved that the two nodes give the same rows in the same order, it calls
`unify(old type, new type)`. A merge can change which alignment is the
representative, and with it the letter a `TypeFormatter` shows, so a plan
is formatted after rewriting, not during it.

#### Example (university catalog)

`results`:

| # | student_name | course_title | grade |
|---|---|---|---|
| 0 | Ada | Signals and Systems | 91 |
| 1 | Grace | Information Theory | 88 |
| 2 | Katherine | VLSI Design | 94 |
| 3 | Ada | Information Theory | 89 |

```
group(results, by: {course_title})[course_title = "Information Theory"]
  ->{course_title, n: count(value)}
```

Result: `[{course_title: "Information Theory", n: 2}]`. The plan
(`%7` and `%12` abbreviated):

```
%0 = scan 'results' : {student_name: text, course_title: text, grade: int} @ (A,)
%1 = field_access %0 "course_title" : text @ (A,)
%2 = struct {course_title: %1} : {course_title: text} @ (A,)
%3 = group %0 by %2 : {key: {course_title: text}, value: {student_name: text, grade: int} @ (C,)} @ (B,)
%4 = field_access %3 "key" : {course_title: text} @ (B,)
%5 = field_access %4 "course_title" : text @ (B,)
%6 = field_access %3 "value" : {student_name: text, grade: int} @ (B, C)
%7 = struct {course_title: %5, value: %6} : {course_title: text, value: {…} @ (C,)} @ (B,)
%8 = field_access %7 "course_title" : text @ (B,)
%9 = literal 'Information Theory' : text
%10 = lift %9 to %7 zip_depth 0 depth 1 : text @ (B,)
%11 = function = (%8, %10) : bool @ (B,)
%12 = filter %7 by %11 : {course_title: text, value: {…} @ (C,)} @ (D,)
%13 = field_access %12 "course_title" : text @ (D,)
%14 = field_access %12 "value" : {student_name: text, grade: int} @ (D, C)
%15 = aggregate count %14 : int @ (D,)
%16 = struct {course_title: %13, n: %15} : {course_title: text, n: int} @ (D,)
%17 = projection %16 over %12 depth 1 : {course_title: text, n: int} @ (D,)
```

| Alignment | Origin, minting node | Meaning | In this data |
|---|---|---|---|
| A | catalog entry `results` | rows of `results` | 4 rows |
| B | groups, `%3` | the groups | S&S, IT, VLSI |
| C | value, `%3` | each group's rows | `[0]`, `[1, 3]`, `[2]` |
| D | rows, `%12` | the groups the filter keeps | IT |

C stays under D in `%14`: the filter doesn't touch lists inside a row.
Every value at `(D, C)` comes through `%12`, so the guarantee holds.

**The rewrite: filter before grouping.**

```
group(results, by: {course_title})[course_title = "Information Theory"]
   ⟶  group(results[course_title = "Information Theory"], by: {course_title})
```

It is sound because the predicate reads only the key. Group order is the
order in which each key first appears, and removing whole groups doesn't
reorder the rest. Each group keeps its rows, in input order.

1. **Build the new form:**
   - `%20 = lift %9 to %0 zip_depth 0 depth 1 : text @ (A,)`
   - `%21 = function = (%1, %20) : bool @ (A,)`
   - `%22 = filter %0 by %21 : … @ (E,)`. E is minted by `%22` as rows:
     rows 1 and 3.
   - The key struct over `%22` follows, then
     `%23 = group … : {key…, value… @ (G,)} @ (F,)`, minting F (groups)
     and G (value). Then the struct `{course_title, value}`,
     `%24 : … @ (F,)`.

   `%1` and `%9` are reused.
2. **Unify.** `%12`'s type is `{course_title, value: … @ (C,)} @ (D,)`,
   and `%24`'s is `{course_title, value: … @ (G,)} @ (F,)`.
   `unify(type of %12, type of %24)` merges D with F, and C with G. E
   merges with nothing: it is a different list (2 rows, not 4). Unifying
   the types position by position means a rewrite cannot forget the
   nested `value` alignment.
3. **Replace `%12` in its consumers.** `%13`, `%14` and `%17` are rebuilt
   over `%24`. Their types now say F where they said D; through the
   representatives they compare equal. A consumer that was not rebuilt
   still compares equal to the rebuilt ones.
4. **What's left.** `%3`–`%12` become unreachable. D and C live on as
   representatives. An alignment holds no reference to its minting node,
   so it outlives that node without keeping it in memory.

#### Rewriting one plan in place, or an e-graph

Rewrites can be driven in two ways, both using the same alignments,
representatives and `unify`:

- **Rewriting one plan in place.** As in the example: each rewrite
  replaces a node, rebuilds above it and merges alignments.
- **An e-graph.** The optimizer keeps *classes*: sets of nodes known to
  compute the same value, with inputs pointing to classes, not nodes.
  - A rewrite adds the new form to the old form's class instead of
    replacing it, and unifies the two types.
  - After a merge, nodes whose inputs became the same class merge too.
  - At the end, one node per class is chosen by a cost model.

| | Rewriting one plan in place | E-graph |
|---|---|---|
| Built on | representatives, `unify`, per-node type rules | the same, plus: the class structure, merging after merges, matching against classes, stopping limits, a cost model, and choosing a plan |
| Plans found | rule order is chosen by hand, and an early rewrite can block a better one | explores all forms and picks by cost |
| Adding a node kind | the node, what it mints, its type rule, its checks | the same, plus its cost |
| Adding a rule | a function, with the soundness condition "same rows, same order" | the same, plus: valid in both directions, and must not blow up saturation |
| Debugging | one plan at each step, readable as the LQP text | needs tooling to inspect classes |

An optimizer prototype (`docs/optimizer-spike.md` on branch
`optimizer-analysis`) measured both. On generated queries the e-graph
found slightly fewer nodes (−19.9% against −18.5%) but saved less work
(−20.4% against −25.1% with a tree-size cost), and did better on both for
nested queries. On long chains of definitions, rules applied in
constructors took 0.7 s at 35k nodes; saturating the e-graph took 225 s at
8.7k nodes.

The executor and display see one plan either way, and an e-graph can be
added later as an optimizer module without changing alignments, the
builder or the executor.

## Alternatives not taken

- **Alignments as a record of where a list came from, identifying
  nothing.** Rewrites and facts attached to a list (row counts, order)
  need equal alignments to mean the same rows in the same order.
- **Recording each axis's owning axis in its `Axis`.** That fixes a lift
  that regroups without new alignments, but not `single` or row access:
  no position can name "the row `single` picked", so those still need
  fresh alignments. The plan already shows the regrouping through the
  `LiftNode`.

## Open questions

- Does the language define any normalization, so that "the same
  expression" is well defined (for example `x[p][q]` against `x[q][p]`)?
- How do operations with unspecified order (a future `sort` with ties)
  mint? Two of them must not share an alignment unless their results are
  guaranteed equal.
