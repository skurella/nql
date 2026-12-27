---
type: implementation
title: "LQP"
summary: "The logical query plan is a single-tier DAG: every computation is a node that produces one value, and an edge is a slot of its consumer."
---

# LQP

How an NQL query is represented between its AST and execution.
The LQP (Logical Query Plan) is the data structure that optimization
passes rewrite and the executor walks. This page fixes the
*shape* of that data structure: what counts as a node, what counts as
an edge, and where a computation like `a + 1` lives in the graph.

## Nodes and edges

The LQP is an **operator graph**:

- An LQP node is an **operator** producing a single value. The
  value's *type* may be scalar (a literal, a scalar `Function`)
  or complex (a struct with several fields, or a table — a struct
  whose own type carries non-empty cardinality, materialized as a
  list of row-shaped values).
- A consumer that wants the whole produced value holds a direct
  reference to the producer node. That works regardless of type:
  scalar consumers read scalars, and consumers that operate on a
  struct or table as a unit (e.g. `flatten`, a future `sort`, or
  table-to-struct conversion) read it as a unit.
- A consumer that wants to *destructure* a complex value — pull
  out one field of a struct, one column of a table — does so via
  a **`FieldAccessNode`**. The same node kind handles both: when
  the producer is a singleton struct it reads one field; when the
  producer is a table (struct with non-empty cardinality), it
  extracts the corresponding column. The dispatch falls out of
  the cardinality of the producer's `output_type`.
- References never reach into a producer's interior in any case.
- This makes "what does this node consume from each input?" a
  *local* question, which is the precondition for column-flow
  rewrites (pruning, predicate pushdown, projection elimination,
  partition-aware planning).

An edge is a slot of the consumer: the graph is what you derive by
walking every node's slots, and there is no separate edge relation and
no separate `PortRef` value type. Calcite uses a flat `RexInputRef`
value where the LQP has a `FieldAccessNode`; a regular node keeps the
substrate uniform, so pattern matchers and rewrites only ever see
nodes.

## Single tier

Where do scalar expressions like `a + 1` or `upper(name)` live in the
graph?

We've gone with **single-tier**: every computation — scalars,
struct constructors, struct projections, scans, filters and lifts
— is a top-level LQP node in one DAG. There is no separate
"expression" tier nested inside operators.

**One node kind, one DAG.** `LiteralNode`, `FunctionNode`,
`ProjectionNode`, etc. are all peers in the same
graph; references between them are direct edges.

The plan of `{a: 1}.{b: a, c: b + 2}`, in the **literal AST-built
form**, what the LQP builder produces before any optimization passes
run:

```mermaid
flowchart BT
    Lit1["Lit(1)"]
    Struct["Struct"]
    Lit2["Lit(2)"]
    AccessA["FieldAccess(a)"]
    Call["Function +"]
    Fields["Struct"]
    Proj["Projection"]

    Lit1 -- "a:" --> Struct
    Struct -- "input" --> AccessA
    AccessA -- "left" --> Call
    Lit2 -- "right" --> Call
    AccessA -- "b:" --> Fields
    Call -- "c:" --> Fields
    Fields -- "value" --> Proj
    Struct -- "input" --> Proj

    classDef scalar fill:#efe,stroke:#585
    classDef op fill:#eef,stroke:#558
    classDef access fill:#fed,stroke:#a60
    class Lit1,Lit2,Call scalar
    class Struct,Fields,Proj op
    class AccessA access
```

[How names become edges](name-lowering.md) says why `Function.left` and
the `b:` field of the projection's struct point at one shared node.

Properties of this design:

- Identity is global: every node — including `FieldAccessNode` —
  is poke-able from the outside.
- Sharing is *possible* across the whole query — two struct projections
  that both compute `a + 2` off the same struct *can* share the
  same `Function` node (and the same `FieldAccess(a)`
  underneath it). In today's builder a name lowers to the node it
  resolved to, so references to a sibling field or to a bound name
  share that node ([how names become edges](name-lowering.md) says
  which field reads do); a name that needs a lift gets its own
  `LiftNode` over that node at each reference. Expressions are
  never compared: a textually-repeated `a + 2` lowers to two separate
  `Function`s, and each read of a catalog name is its own `ScanNode`; a future CSE pass would coalesce
  structurally-equal subtrees. The point for the design is that
  single-tier *allows* cross-operator sharing without restructuring
  — two-tier doesn't, regardless of pass.
- A `StructNode` holds only `(name → node)` fields, and a
  `ProjectionNode` an input and one value — no nested expression tree.

The alternative, a two-tier plan whose operators own their
expressions, is in [single-tier or two-tier](single-tier-or-two-tier.md);
[NQL is not SQL](nql-is-not-sql.md) says why the precedent of SQL
planners does not settle the choice.

## Behavior is type-directed

A `Function(+, lhs, rhs)`
doesn't carry a row-context marker; its behavior is decided by
the *types* of its inputs. Today's dispatch is strict: at least one
operand must be one value per row of the enclosing context `K`; two
operands that are both lists in each row are an annotation error.
Broadcasting the per-row operand over the other is represented by an
explicit `LiftNode` (`zip_depth = len(K)`) inserted by the LQP builder,
so the Function node itself still only sees matching cardinalities —
keeping the dispatch table small.
The builder's type inference is the dispatch table.

[Lifts](lifts.md#exact-inputs) has the table of operand cardinalities.
Two nodes do record the length of `K`, as `depth`: `ListLiteralNode`
and `ProjectionNode`; an `AssertPresentNode` records the level it makes
present, and a `LiftNode` how many of its donor's axes it lifts to, as
`depth`.

## A projection holds its input and one value

A projection step `x.(e)` lowers to a **`ProjectionNode`** with an
`input` edge to the rows the step is applied to, the input of the
step's context, and a `value` edge to `e`: one value per row of its
input's first `depth` axes, fewer than all of them when the step's
elements are themselves lists. A struct projection `x.{…}` is `x.({…})`: its value is the
`StructNode` of its struct. For `{a: 1}.{b: a, c: b + 2}` above, the
input is the struct `{a: 1}` and the value the struct `{b: …, c: …}`.
The value often reads its input too, through a `FieldAccessNode`; the
duplicate edge is execution-free (memoization de-dupes).

A projection gives null where its input's row is null, whatever its value
holds there. Where its input is optional at its depth, one optional value
per row of `K` or a list's optional element, its output is that of its
value, made optional, and the value is built over `input!` (an
`AssertPresentNode`): in a null row, what it reads of the input are error
values, which the projection drops with the rest of its value there. `x.f` on an optional struct is still a `FieldAccessNode`, which
gives null for a null struct, and a step on an optional list adds no node: the optional axis stays
in its context.

A **`StructNode`** is one struct per row of its cardinality, from its
fields, and has no input edge, whether it is a struct literal, the
struct of a struct projection or a function argument's struct: every
field already starts with the struct's cardinality, since a name or
literal is lifted where it is read ([lifts](lifts.md)). For
`customers.{report: {name: name}}`, the inner `report` struct is one
`StructNode` at `customers`' cardinality, and the outer struct holds
it as a field. A struct without fields has nothing to give its rows:
like a literal, it is one `{}`, lifted to the context. No node carries
a row-context marker; the executor reads the depth of the rows from
the cardinality of a node's `output_type`.

## The other nodes

What each node holds and checks is in its docstring
(`python/nql/planner/lqp/__init__.py`), and the cardinality of its
result in [operator cardinality](operator-cardinality.md). No node
owns an expression: a `FilterNode`'s predicate and a `GroupByNode`'s
key are edges to nodes of the same DAG. A node checks its own
structural invariants when it is constructed, so a rewrite that builds
nodes is checked too, not only the LQP builder.

## Why

- We want to experience this model's strengths and limitations
  first-hand, including for nested data, before deciding it
  doesn't work. SQL precedent doesn't import cleanly here (see
  [NQL is not SQL](nql-is-not-sql.md)) — neither design is the
  obviously-right one.
- Type-driven dispatch removes the worst of the "where does this
  expression run?" inference fears: operand types pin the
  behavior at every node, no global walks needed.
- Single-tier preserves rewrite uniformity — one matcher, one
  substitution path, one substrate.
- It's not a one-way door. Two-tier is reachable from here by
  introducing operator-owned expression scopes if column-flow
  rewrites become the dominant work and single-tier's overheads
  bite.

## Follow-up

- **Use-lists / def-use chains.** Today, "who reads node `Y`?"
  (or "who reads field `a` of struct `S`?") is an O(N) walk over
  every node's slots. For realistic column-flow rewrites we'll
  want a reverse index: per node, a `list[(consumer_node,
  slot_name)]` of consumers; consumers that destructure a
  complex-typed producer naturally split by the access node
  sitting between them, which falls out of the graph shape for
  free. This is a **performance optimization** — the IR's
  semantics don't change, only the cost of inverse queries.
  Standard LLVM/MLIR pattern; defer until a pass actually needs
  it.
- **Revisit two-tier.** If column-flow rewrites become the
  majority of optimizer work and the global-walk pattern is the
  bottleneck, evaluate two-tier or a hybrid (e.g. operator-scope
  annotations on scalar nodes):
  [single-tier or two-tier](single-tier-or-two-tier.md).
- **Concrete nested-table queries.** The nested-table primitives have landed
  (`flatten`, aggregates): work through a
  handful of realistic nested queries (per-user stats over nested
  `orders`, then aggregate; see [flatten](../language/flatten.md)) to see what genuinely bends in
  single-tier.

**Expected rewrite passes** (none implemented yet) shorten the plan
of `{a: 1}.{b: a, c: b + 2}` above:

- *Static field-access shortcut*: when a `FieldAccess(producer,
  "a")` reads from a `StructNode` whose `a` field is
  statically known, replace the access with the bound node
  directly. Here that rewrites
  `FieldAccess(Struct{a: Lit(1)}, "a")` to `Lit(1)`,
  collapsing both the access and the dependence on the struct literal's `StructNode`.
- *Constant folding*: `Function(+, Lit(1), Lit(2)) → Lit(3)`.
- *Projection elimination*: a passthrough struct projection whose
  fields are all single-source can be replaced by its input.

Both passes treat access nodes as just-another-pattern in the same
DAG; this is the payoff of "one substrate."

The static shortcut is easy when the producer is a singleton struct,
since both sides are concrete at build time. A column of a table
generally cannot be shortcut at build time, because its values are not
materialized until execution.
