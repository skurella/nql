---
type: implementation
title: "Rewrites compared"
summary: "Column pruning, CSE, predicate pushdown, projection elimination, equality saturation and execution under the single-tier and the two-tier design."
---

# Rewrites compared

How common optimizer rewrites, and execution, look under
[each design](single-tier-or-two-tier.md): **A** is single-tier, the
[LQP](lqp.md) as built, and **B** is two-tier.

## Column pruning

> *"Given the output fields a downstream consumer needs from me,
> which fields of my input do I actually need?"*

- **A:** for each requested output, walk the field's referenced
  node and follow the DAG until you hit access nodes that read
  from the input. The set of `(input, field_name)` pairs covered
  is your needed input fields. The walk crosses arbitrarily many
  scalar nodes; the answer is correct but not one-line.
- **B:** each field's expression tree exposes its `InputRef`s
  directly; union them. The answer is the union of `InputRef`s
  reachable in your *own* expressions — strictly local.

Both are tractable. B is one structural traversal of "my own
contents"; A requires walking through (potentially shared) scalar
DAG until you reach access nodes that bottom out at the input.

## Common subexpression elimination (CSE)

> *"Two expressions compute the same thing — make them the same
> node."*

- **A:** *intrinsic across the whole query*. Build the BinaryExpr
  once, use it in two places. Even across operators: two
  struct projections that compute `upper(name)` from the same input share
  the LQP node.
- **B:** intrinsic *within* an operator (expressions are a DAG
  inside). Across operators, you'd have two physical copies — to
  share, you must hoist the expression out into its own operator
  (a "compute" operator that exposes the value as a port) and
  rewire the consumers. That's a real rewrite, not a graph-level
  identity.

This is the biggest single asymmetry between the designs.

## Predicate pushdown

> *"Move a filter through a struct projection that doesn't touch the
> filter's columns."*

- **A:** the filter is an operator; its predicate is a top-level
  scalar node whose leaves are access nodes reading from some
  upstream producer. Pushing the filter "below" a struct projection
  means the filter operator goes before the struct projection in the
  operator graph. The predicate's access nodes may already point
  past the struct projection at the upstream producer (since every node
  is globally addressable), in which case the rewrite is just
  operator reordering — no edge fix-up.
- **B:** the filter operator owns its predicate. To push past a
  struct projection P, you rewrite each `InputRef` in the predicate from
  `P.x` to `P.input.x` (only valid if P passes `x` through
  unmodified). Then move the filter operator below P. Mechanical,
  local.

Comparable in difficulty; B's rewrite is more rote-bookkeeping, A's
is more "the graph already says it."

## Projection elimination (drop a passthrough `.{*}`)

- **A:** remove the struct projection's projection and struct, which only
  name other nodes as their outputs; every consumer that was reading
  one of its output fields (via `FieldAccess(projection, name)`)
  gets rewritten to read the corresponding input field instead
  (`FieldAccess(projection.input, name)`). One pass over the
  consumers.
- **B:** same, but you also need to walk every expression in every
  consumer and rewrite `InputRef(P, x)` → `InputRef(P.input, x)`.
  Slightly more bookkeeping; still local.

## Equality saturation / pattern-based rewrites

> *"Apply rewrite rules like `x + 0 → x` everywhere they match."*

Take a query where `total` happens to be redundant arithmetic:

```nql
users.{*, total: price + 0}.{adults: total > 18}
```

And two rewrite rules we want to fire:

1. *Strip `+ 0`*: `BinaryExpr(+, ?expr, Lit(0)) → ?expr`.
2. *Drop a no-op struct projection*:
   `Projection(?input, [(name, InputRef(name)) for name in ?input.ports]) → ?input`.

Both rules say the same kind of thing — "match this subgraph
shape, splice this other shape in its place." Whether they share
machinery depends on the design.

- **A:** every node lives in one DAG. The rewrite engine matches
  patterns against that DAG; substitution is "swap node X for
  node Y, everyone pointing at X now points at Y." Both rules
  use the same matcher and the same substitution path. Adding a
  third rule (e.g. `users.filter(true) → users`) requires no new
  infrastructure — it's just another shape in the same vocabulary.

  This is what e-graph engines like `egg` rely on: one node kind,
  one rule language, one saturation loop. It only works if the IR
  really is one substrate.

- **B:** rule 1 lives at the *expression* tier; rule 2 lives at
  the *operator* tier. They have to be implemented twice:

  - The expression rewriter walks the expression DAG inside one
    operator. It sees `BinaryExpr`, `Lit`, `InputRef`. It does
    not see operators or how rewrites would propagate to
    consumers — substitution is local to this operator's expression
    DAG. Rule 1 is registered here.
  - The operator rewriter walks the operator graph. It sees
    `Projection`, `Filter`, etc. and the `(producer_op, port_name)`
    edges between them. When it replaces an operator, it has to
    rewire every consumer's `InputRef`s that pointed at the old
    operator's ports. Rule 2 is registered here.

  Concretely, this is exactly the Calcite split: `RexNode → RexNode`
  rules (rule 1's cousins — arithmetic simplification, constant
  folding, predicate normalization) are written against one API;
  `RelNode → RelNode` rules (rule 2's cousins — filter pushdown,
  join reorder, projection elimination) are written against
  another. Two rule registries, two matchers, two test harnesses.

  Concretely-concretely: with rule 1 implemented and you spot a
  rewrite that wants to *promote* a scalar simplification into an
  operator-level change (e.g. "this BinaryExpr collapsed to a
  constant; the struct projection now has a constant field; therefore
  the downstream filter can be folded") — that's two rule firings
  in two engines with a synchronization step between them, not one
  e-graph saturating to a fixpoint.

A's payoff is a single substrate that the same engine can saturate
end-to-end. B's overhead is the recurring tax of two engines and
their interop, which production planners accept because they spend
much more time on column-flow rules (where B is actively better)
than on algebraic simplification.

## Execution: where does a scalar expression run?

The hard question once we have tables: when a query iterates over
a table's rows, how does the executor know which scalar
expressions to re-evaluate per row vs. evaluate once?

Suppose `users` is a table with columns `name`, `age`. Query:

```nql
users.{name, doubled_age: age * 2}
```

`age * 2` must evaluate *once per row*. How does the executor know?

- **A (single-tier):** the LQP has a top-level
  `BinaryExpr(*, users.age, Lit(2))` node. It carries no marker
  saying which row context it runs in. Behavior is decided by
  **types**: the builder already knows `users.age` is a
  `column<int>` and `Lit(2)` is `int`. The conceptual dispatch
  table is a small overload set on `BinaryExpr +`:

  | lhs type | rhs type | semantics |
  | --- | --- | --- |
  | scalar | scalar | scalar add, evaluated once |
  | column | scalar | broadcast: per-row add against constant |
  | scalar | column | broadcast (mirror) |
  | column | column | pointwise: per-row add over aligned columns |

  *Implementation note:* today the actual `FunctionNode` only
  supports operands at the same cardinality. The two broadcast
  rows are handled by inserting an explicit `LiftNode` above the
  operand that is one value per row at build time — so what the executor sees at the `FunctionNode` is
  always a matching pair. The end-to-end behaviour matches the
  table above; the conceptual dispatch and the runtime dispatch
  agree.

  No global "row context" inference, no LCA walk over the
  operator DAG. The same `BinaryExpr` node kind handles both
  `{x: 5}.{a: x + 1}` (scalar+scalar → one-shot) and
  `users.{a: age + 1}` (column+scalar → per-row, after the
  builder's lift insertion). The builder has already pinned
  the operand types, so executor dispatch is a local lookup at
  the node.

  Multi-column cases (`users.{name, total: price * qty}` where
  `price` and `qty` are both columns of `users`) are column+column
  under the same dispatch — both columns come from the same
  table, so the iteration is unambiguous.

  Worth checking whether genuinely multi-table queries break
  this. A worry from the SQL world is that with two unrelated
  tables feeding one scalar node, the executor would have to
  compute the *least common ancestor* (LCA) — the lowest operator
  in the operator DAG that has both tables in scope — to know
  which iteration the scalar runs in. Consider a customer with
  an `orders` list and an `items` list on each order:

  ```nql
  customer.{
    name,
    lifetime_spend: sum(flatten(orders.items).(price * quantity))
  }
  ```

  `flatten` concatenates the order and order_item levels into one
  list of items, and the projection evaluates
  `price * quantity` once per item, so both operands are fields of
  the same item: columns at the same cardinality. The
  BinaryExpr sees one column-typed input on each side —
  column+column dispatch, unambiguous iteration. `sum(...)` is
  itself a reducing operator that folds the list of items into a
  scalar per outer customer row; the surrounding
  `customer.{...}` struct projection sees `lifetime_spend` as a scalar.
  At no point is a single BinaryExpr asked "of these two table
  inputs, which iteration are you in?" — NQL's correlation
  primitives always route a multi-table computation through an
  operator that resolves the iteration before any scalar consumer
  reads it.

- **B (two-tier):** the BinaryExpr lives inside the struct projection's
  expression fields. The struct projection has an explicit input edge
  to `users`. The expression's row context is *structural*: an
  expression inside an operator runs in that operator's iteration
  scope. The struct case is the same: the BinaryExpr lives inside
  the struct's fields, runs once when the struct is
  materialized. Each operator type has its own well-defined "what
  does it mean for an expression to live in me," and the
  expression's location in the structure picks the answer.

  The cost: an expression's identity is local to its operator.
  Moving an expression into a different operator (e.g. an
  optimization that wants to evaluate it earlier) is a real
  rewrite — substitute the expression and rewrite its `InputRef`s
  to match the new operator's input. In A, the same move is just
  "change the inputs of the scalar node," because the scalar node
  doesn't know where it runs anyway.

The asymmetry: B *bakes the row context into the structure*; A
*reads it off the operand types*. We've gone with A because
type-driven dispatch covers the cases we actually have, and the
flexibility (one substrate, free intra/cross-operator sharing)
buys more than the structural pinning costs.
