# LQP

How an NQL query is represented between its AST and execution.
The LQP (Logical Query Plan) is the data structure that optimization
passes rewrite and the executor walks. This document fixes the
*shape* of that data structure: what counts as a node, what counts as
an edge, and where a computation like `a + 1` lives in the graph.

> **Scope of this document.** Concerned with the static shape of the
> LQP — node kinds, edge kinds, ownership. Operator semantics
> (filter, join, aggregate, etc.) and execution strategies (streaming
> vs materialized) are out of scope and will get their own specs as
> they land.

## Background

We've already committed (see `docs/scope.md` and the column-flow
discussion that motivated this doc) to an **operator graph** model:

- An LQP node is an **operator** producing a single value. The
  value's *type* may be scalar (a literal, a scalar `BinaryExpr`)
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
  the producer's `output_type.cardinality`. (We may split this
  into `FieldAccessNode` + `ColumnAccessNode` later if a pass
  benefits from the distinction; today they're one node.)
- References never reach into a producer's interior in any case.
- This makes "what does this node consume from each input?" a
  *local* question, which is the precondition for column-flow
  rewrites (pruning, predicate pushdown, projection elimination,
  partition-aware planning).

What this document settles is the next question down: **where do
scalar expressions like `a + 1` or `upper(name)` live in the graph?**

## Caveat: NQL is not SQL

Before importing precedent, note that NQL's data model is unlike
SQL's, so the conventional planner shapes don't decide things for
us.

It's tempting to read "Calcite/Postgres/DuckDB/Substrait all chose
two-tier (operators contain row expressions), therefore so should
we." But the relational world's two-tier choice is partly inherited
from SQL itself — SQL syntactically separates `SELECT <expr>` from
`FROM <table>`, and expressions can never *be* relations. The IR
mirrors the language.

NQL is different. It nests:

- A struct field's value can be a table:
  `{name: text, orders: table(id: int, total: float)}`.
- A query can convert a table into a struct-of-slices and back.
- A projection produces a struct, but a struct field can in turn
  be the input to another projection.

So in NQL, "operator-shaped" vs "expression-shaped" isn't a clean
syntactic partition the way it is in SQL — it's a property of the
*type* of a value. Both the single-tier and two-tier designs we'll
look at below have to answer questions SQL planners never have to;
in particular, a single struct can hold both scalar and
table-valued fields side by side, and converting between table and
struct-of-slices means the same node's output can shift between
a table value and a struct whose fields happen to be columns.

The reference points are still informative — just don't import
their conclusions:

| System | Choice | Why it works there |
| --- | --- | --- |
| LLVM SSA | Single-tier | Values are scalar; no nesting; basic blocks own values uniformly. |
| Postgres / Calcite / DuckDB / Substrait | Two-tier (`Rel`/`Plan` + `Expr`/`Rex`) | SQL syntax already splits the two; no struct-of-table or table-of-struct in core SQL. |
| egg, e-graph engines | Single-tier | Works best when the IR is one substrate; tier distinctions can be encoded as node fields, but cross-tier rules are easier when there's no tier boundary at all. |

## Decision: single-tier with type-driven dispatch

We've gone with **single-tier**: every computation — scalars,
struct constructors, projections, scans, filters and lifts
— is a top-level LQP node in one DAG. There is no separate
"expression" tier nested inside operators. Concretely:

- **One node kind, one DAG.** `LiteralNode`, `BinaryExprNode`,
  `ProjectionNode`, etc. are all peers in the same
  graph; references between them are direct edges.
- **Edges are slots-on-consumers; field/column reads go through
  one access node kind.** A consumer slot holds a direct reference
  to another LQP node, regardless of that node's value type. When
  the consumer wants one field/column of a complex-typed producer,
  it points at a **`FieldAccessNode(producer, "a")`** — the same
  node kind for both struct field reads and table column reads.
  Execution dispatches on the producer's `output_type.cardinality`:
  empty → struct dict lookup, non-empty → column extraction. When
  the consumer wants the whole value (a scalar consumer reading a
  scalar, or an operator that takes a struct/table as a unit —
  e.g. a future `sort` or table↔struct conversion), it references
  the producer directly with no wrapper. The graph is what you
  derive by walking every node's slots; there is no separate edge
  relation and no separate `PortRef` value type.
- **`ProjectionNode` carries an explicit `input` edge when its
  output cardinality is non-empty.** Singleton struct literals
  (cardinality `()`) leave it `None` and reach their data through
  `FieldAccessNode` children or sibling-ref direct edges, as the
  bullet above describes. A table projection at cardinality `(A,)`
  always points at its input — even when every field already
  references it through a `FieldAccessNode`. The duplicate edge is
  execution-free (memoization de-dupes) but gives the executor a
  uniform shape source for cases where fields don't naturally
  cover the input (`customers.{}`) and serves as the donor for the lifts
  of names and literals in its fields. A struct literal embedded inside a table projection
  also lowers to a `ProjectionNode` with this input edge: for
  `customers.{report: {name: name, totals: sales.total}}`, the inner
  `report` projection uses `customers` as its input edge so it can
  assemble one report per customer. Every child already starts with the
  projection's cardinality: a name or literal is lifted where it is read
  (below). This isn't a
  retreat from "no row-context marker"; the executor still dispatches on
  `output_type.cardinality`, not on the edge's presence.

  The builder finds this shape source in the context of the last frame
  pushed on the scope ([scope.md](scope.md)): the parent LQP is the
  context's input (a donor, for an `into:` struct), and there is none
  outside every projection, value projection, filter and `group`
  argument. When it
  lowers a projection, it first builds the projection input, then builds
  every projection field in a context whose input is
  that input LQP, or a donor with the step's rows. A value
  projection `x.(e)` is lowered the same way as a single field and has no node of
  its own: its LQP is `e`'s, built with `x`'s LQP as the parent, so it
  computes one value per element of `x`. Each AST node
  is built exactly once; a name that resolves to a field of an input
  frame's element lowers to `FieldAccessNode(input, field)` over the
  LQP held by the input frame *that resolved the name* — the innermost
  input, or an enclosing projection's, value projection's or filter's
  input when the name comes from an outer frame
  (`title` in `courses.{x: labs.{t: title}}`).
  When the name resolves in a frame whose context is shorter than the
  current one, the reference wraps it in a `LiftNode` over the innermost
  input, zipped with the axes of that frame's context and broadcast over
  the rest (`zip_depth`, docs/scope.md); a literal is lifted the same way
  with `zip_depth` 0. Struct literals use the same parent LQP as a lift donor only when the
  struct literal itself has non-empty cardinality. So
  `customers.{report: {name: name}}` gives the inner `report`
  projection an input edge to `customers`, while `{report: {x: 1}}`
  outside any table remains a singleton projection with no input edge.
  A table read inside a row uses the same mechanism: in
  `customers.{name, totals: sales.total}`, `sales` is lowered to
  `LiftNode(Scan(sales), donor=customers, zip_depth=0)` and `.total`
  reads the lifted value, so each customer row receives the full
  sales-shaped inner value.
- **`FilterNode` carries an explicit `input` edge and a predicate edge.**
  The predicate is another top-level LQP node, not an expression owned by
  the filter. For `customers[age >= 30].{name}`, the predicate's `age`
  reference lowers to `FieldAccess(customers, "age")`; the projection
  above the filter then reads `FieldAccess(filter, "name")`, so consumers
  above the filter are wired to the filtered value. A filter mints a
  fresh alignment for the filtered axis. Filtering `customers @ (A,)`
  produces a value at a new alignment `(B,)`; filtering nested
  `orders @ (A, B)` preserves the outer `A` and produces `(A, C)`.
- **`GroupByNode` carries an explicit `input` edge and a `key` edge.**
  For `group(products, by: {cheap})`, the node consumes the whole products
  table, and `key` is the `by:` struct built as a `ProjectionNode` over that
  input: one key struct per row, so keys may be computed expressions. Rows
  with equal keys form a group. The output is a new table with two
  fields: `key`, the group's key struct, and `value`, a nested table of
  the non-key input fields in each group. Which input fields `value` keeps is read from
  the node's `output_type`, so that type is load-bearing. The input has
  exactly one axis past its enclosing context `K`; grouping replaces it
  with one fresh grouped alignment and gives
  `value` its own fresh nested alignment, because the row set changes.
  `group` assembles its output rows with a `ProjectionNode` over the
  `GroupByNode`: the fields of `key`, then `value`, or the fields of
  `into:` when it is given. `into:` lowers to a `ProjectionNode` over the
  group's `key`: `it` is the group node's `value` field, a field of the
  group's elements is a field access of that, a list per group, and a key
  field is a field access of `key`.
- **`FlattenNode` carries one `input` edge.** For `flatten(x)` it
  concatenates every axis of `x` past its enclosing context `K` into one
  list with a fresh alignment, once per row of `K`: `flatten(courses.lectures)`
  takes `(A, B)` to `(C,)`. The input needs at least two axes past `K`.
- **`AggregateNode` folds the first axis past `K`.** It carries a
  single `operand` edge — the value being folded — a `function`
  (`count`, `sum`, `min`, `max`, `avg`, `any`, `all`) and the `signature`
  the builder chose for the operand's elements. Output cardinality is the
  aggregate's enclosing context `K`
  (the row cardinality of the innermost projection, value projection,
  filter predicate, or `group` `by:` or `into:` struct,
  `()` at top level). The operand starts with `K` and must be longer;
  the first axis past `K` is folded, and any axes
  past it belong to the folded elements. `output_type` alone records
  the target. At top level `count(customers)` reduces `(A,)` to `()`
  and `count(customers.orders)` reduces `(A, B)` to `()`, counting
  customers; `sum(flatten(customers.orders.total))` totals every
  order; inside `customers.{t: sum(orders.total)}` the path
  reduces `(A, B)` to `(A,)`.
  Inside `courses.{n: count(students)}`, `students` is lifted to each
  course, `(A, D)`, and reduces to `(A,)`. Compare with `LiftNode` (depth-additive), `FilterNode`
  (depth-preserving, alignment-replacing), `ProjectionNode`
  and `UnaryExprNode` (depth-preserving, alignment-preserving; a
  projection without fields may keep only a prefix of its input's axes).
  `count` accepts any element type, lists included; the others take
  scalar elements: `sum`, `min`, `max` preserve the
  numeric scalar kind, `min` and `max` made optional; `avg` returns
  `float?`; `any` and `all` take and return `bool`. Lowering is
  one-armed: build the operand under the same parent, cast it where the
  signature chosen for its elements needs it (`avg` of ints), and wrap it
  in an `AggregateNode`.
- **Resolving an optional value.** `??`, `has_value` and `!` are
  `CoalesceNode`, `HasValueNode` and `AssertPresentNode`
  ([types.md](types.md#resolving-an-optional-value)).
- **Casts.** A `CastNode` converts each element of its `operand`, at every
  level of its lists, to `target`, the type of one element, through the
  conversion the type catalog declares; it keeps the operand's axes, a null
  list or element gives null, and a value that does not convert an error
  value. `cast_if` (a null instead of an error) comes with explicit casts.
  The builder inserts an implicit cast where the signature it chooses for an
  operator or aggregate takes another element type than an argument has, by
  a conversion the type catalog declares implicit (`int` to `float`), and on
  the side of `??` whose element converts to the other's. An operand that a
  binary operator lifts is cast before the lift, once per row of `K`; a
  literal or name lifted to `K` where it is read is cast after that lift:
  in `rows.(weight * 2)`, `2` is lifted to each row, then cast.
- **Errors are values.** A node whose computation fails, such as a
  division by zero or `!` on null, gives an error value in that row
  instead of raising, and nodes pass it along like any value. The
  executor raises an error only if the query's result holds it, so the
  plan carries no record of which rows a body applies to
  ([types.md](types.md#error-propagation)).
- **Behavior is type-directed.** A `BinaryExpr(+, lhs, rhs)`
  doesn't carry a row-context marker; its behavior is decided by
  the *types* of its inputs. Today's dispatch is strict: at least one
  operand must be one value per row of the enclosing context `K`; two
  operands that are both lists in each row are an annotation error.
  Broadcasting the per-row operand over the other is represented by an
  explicit `LiftNode` (`zip_depth = len(K)`) inserted by the LQP builder,
  so the BinaryExpr itself still only sees matching cardinalities —
  keeping the dispatch table small.
  The builder's type inference is the dispatch table.

### Why

- We want to experience this model's strengths and limitations
  first-hand, including for nested data, before deciding it
  doesn't work. SQL precedent doesn't import cleanly here (see
  the *NQL is not SQL* caveat below) — neither design is the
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

### Follow-up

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
- **Static-shortcut pass for `FieldAccessNode`.** Building
  everything through `FieldAccessNode` keeps construction uniform:
  every field/column read goes through one. A later pass can
  shortcut the statically-resolvable cases — when a
  `FieldAccessNode(struct, "a")` reads a field whose value is
  already a known LQP node, replace the access with that node
  directly. The struct-field case (singleton-cardinality producer)
  is the easy one because both sides are concrete at build time.
  The table-column case (non-empty-cardinality producer) generally
  cannot be shortcut at build time because the column values
  aren't materialized until execution. This is a **performance/
  cleanup pass**, not part of the IR semantics.
- **Revisit two-tier.** If column-flow rewrites become the
  majority of optimizer work and the global-walk pattern is the
  bottleneck, evaluate two-tier or a hybrid (e.g. operator-scope
  annotations on scalar nodes).
- **Concrete nested-table queries.** Flat tables have landed
  (scan + projection + field access). Once nested-table primitives
  follow (`flatten`, aggregates), work through a
  handful of realistic nested queries (per-user stats over nested
  `orders`, then aggregate; see `docs/query-language.md`
  §Flatten) to see what genuinely bends in
  single-tier.

The remainder of this document records the design space we
considered, since the comparison stays useful for the follow-up
questions above.

## The design space

Take `{a: 1}.{b: a, c: b + 2}`.

Both designs agree on the operator graph: there is a struct-producing
operator and a projection operator above it, connected by a single
input edge. They differ on where the BinaryExpr `b + 2` sits.

### Design A — single-tier DAG ("expressions are operators")

Every computation is a top-level node in one big DAG. The projection
is just a **gatherer**: it names some other nodes as its outputs.
Scalar nodes (`BinaryExpr`, literals, function calls) sit in the same
DAG; each consumer slot holds a direct reference to the producer
node, with destructuring reads (one field of a struct, one column
of a table) going through a `FieldAccessNode`.

The diagram below is the **literal AST-built form** for
`{a: 1}.{b: a, c: b + 2}` — what the LQP builder produces before any
optimization passes run.

```mermaid
flowchart BT
    Lit1["Lit(1)"]
    Struct["Struct"]
    Lit2["Lit(2)"]
    AccessA["FieldAccess(a)"]
    BinExpr["BinaryExpr +"]
    Proj["Projection"]

    Lit1 -- "a:" --> Struct
    Struct -- "input" --> AccessA
    AccessA -- "left" --> BinExpr
    Lit2 -- "right" --> BinExpr
    AccessA -- "b:" --> Proj
    BinExpr -- "c:" --> Proj

    classDef scalar fill:#efe,stroke:#585
    classDef op fill:#eef,stroke:#558
    classDef access fill:#fed,stroke:#a60
    class Lit1,Lit2,BinExpr scalar
    class Struct,Proj op
    class AccessA access
```

How this falls out of scope.md plus build-time memoization:

- `b: a` is a `NamedField` whose `expr` is a `NameRef("a")`.
  When the builder visits this `NameRef` it walks the scope and
  finds `a` in the projection's `input_frame`, which holds the
  already-built `Struct`. It lowers the name to a
  `FieldAccessNode(struct, "a")` with that LQP as producer. The
  builder makes one access node per producer and field, however the
  query reads the field (a name, `it.a`, `.a`, `*`). The reads `group`
  builds itself are its own nodes.
- Visiting `b: a` also enters `b` into the projection's
  `output_frame`, bound to the LQP just built for it: that
  `FieldAccessNode(struct, "a")`.
- When `c: b + 2` is built, the inner `NameRef("b")` walks
  scope, hits the output_frame, and gets back the
  *same* `FieldAccessNode(struct, "a")`.
  That's why `BinExpr.left` and `Proj.b:` point at one shared
  node in the diagram: shared by construction, via the frames holding
  LQP nodes plus the builder's one access node per producer and field.
- `Lit(2)` is consumed whole (no destructuring), so
  `BinExpr.right` references it directly without a wrapper.

Properties of this design:

- Identity is global: every node — including `FieldAccessNode` —
  is poke-able from the outside.
- Sharing is *possible* across the whole query — two projections
  that both compute `a + 2` off the same struct *can* share the
  same `BinaryExpr` node (and the same `FieldAccess(a)`
  underneath it). Today's builder only shares within one query by
  AST identity (so a textually-repeated `a + 2` lowers to two
  separate `BinaryExpr`s); a future CSE pass would coalesce
  structurally-equal subtrees. The point for the design is that
  single-tier *allows* cross-operator sharing without restructuring
  — two-tier doesn't, regardless of pass.
- The projection holds only `(name → node)` fields — no nested
  expression tree.
- Destructuring reads of complex-typed producers go through a
  `FieldAccessNode` — one node kind for both struct field reads
  and table column reads, dispatched at execution by the
  producer's `output_type.cardinality`. Whole-value reads — a
  scalar consumer reading a scalar, or an operator that consumes
  a struct/table as a unit (e.g. `flatten`, a future `sort`, or
  table↔struct conversion) — reference the producer directly
  with no wrapper. This makes "what does this consumer read?" a
  single uniform answer: look at its slots; if the slot points at
  a `FieldAccessNode`, the field/column name is on that node,
  otherwise the consumer takes the whole value. (Calcite uses a
  flat `RexInputRef` value for the same job; we get the same
  effect with a regular LQP node, which keeps the substrate
  uniform — pattern matchers and rewrites only ever see nodes.)

**Expected rewrite passes** (none implemented yet) shorten this:

- *Static field-access shortcut*: when a `FieldAccess(producer,
  "a")` reads from a `ProjectionNode` whose `a` field is
  statically known, replace the access with the bound node
  directly. Here that rewrites
  `FieldAccess(Projection{a: Lit(1)}, "a")` to `Lit(1)`,
  collapsing both the access and the projection dependence.
- *Constant folding*: `BinaryExpr(+, Lit(1), Lit(2)) → Lit(3)`.
- *Projection elimination*: a passthrough projection whose
  fields are all single-source can be replaced by its input.

Both passes treat access nodes as just-another-pattern in the same
DAG; this is the payoff of "one substrate."

### Design B — two-tier (operators contain row expressions)

Operators form one DAG; **row expressions** form trees (or small
DAGs) *inside* their owning operator and reference only that
operator's inputs. Expressions have no identity outside their owner.

```mermaid
flowchart BT
    subgraph OuterProj["Projection"]
        direction TB
        BindB["b ← InputRef(a)"]
        BindC["c ← BinaryExpr +"]
        BCleft["InputRef(a)"]
        BCright["Lit(2)"]
        BindC --> BCleft
        BindC --> BCright
    end

    subgraph InnerStruct["Struct"]
        direction TB
        BindA["a ← Lit(1)"]
    end

    InnerStruct --"input"--> OuterProj

    classDef op fill:#eef,stroke:#558
    classDef expr fill:#efe,stroke:#585
    class OuterProj,InnerStruct op
    class BindB,BindC,BCleft,BCright,BindA expr
```

- Identity is two-tier: operators are nodes in the operator graph;
  expressions are nodes only within an operator's owned tree/DAG.
- An `InputRef` inside an expression names a port on the operator's
  declared input — it has no meaning outside this operator.
- The expression for `c` references `a` via `InputRef(a)` — i.e. it
  reads from the operator's input, not from the projection's own
  `b` field. (Aliasing `b` against `a` is observed via name; the
  shared underlying value is the input's `a` port.)

## Worked example, side by side

`{a: 1, b: a + 1}.{c: b * 2}`.

| Concept | Design A (single-tier) | Design B (two-tier) |
| --- | --- | --- |
| `Lit(1)`, `Lit(2)` | top-level nodes | leaves of expression trees inside their operator |
| `a + 1` (inside the struct) | top-level `BinaryExpr`; `left` points at the same node `a` is bound to (`Lit(1)`), `right = Lit(1)`. *No `FieldAccess` here* — `a` is a sibling in the same struct, resolved through the growing frame to its bound node directly. | expression node *inside* the inner struct, refs `Lit(1)` (no input ports) |
| `b * 2` (inside the outer projection) | top-level `BinaryExpr`; `left = FieldAccess(struct, "b")` because `b` is a field of the projection's *input* struct (a different operator), `right = Lit(2)` | expression node *inside* the projection, refs `InputRef(b)` |
| Inner struct | gathers `a → Lit(1)`, `b → BinExpr(Lit(1), Lit(1))` (after sibling-ref resolution) | owns expressions for `a` and `b`; expressions reference each other intra-operator |
| Outer projection | gathers `c → BinExpr(FieldAccess(struct, "b"), Lit(2))` | owns expression for `c`, which `InputRef(b)`s the struct's port `b` |

In design A every BinaryExpr is poke-able from the outside. In design
B the expression for `b * 2` is encapsulated by the projection;
nothing outside the projection can hold a pointer to it.

**When access nodes appear vs. when fields are read directly.**
Inside a struct, sibling references
resolve through the growing output frame (per `docs/scope.md`).
What the frame holds depends on the kind of field that introduced
the name:

- A *NamedField* (`b: a + 1` in a projection, or `{a: 1, b: a + 1}`'s
  `a` in a struct literal) binds its name to the producer's built
  LQP. A later sibling ref lowers to that LQP — so you get a direct
  edge to the same node, no access wrapper, even from inside a nested
  projection.
  A shorthand field (`{x: 1}.{x}`) is a NamedField too — the parser
  desugars it to `x: x` — so it binds to its `NameRef`'s LQP. That
  `NameRef` usually resolves to a field of the input and lowers to a
  `FieldAccessNode`; a later sibling ref to the field gets that LQP, so
  it shares the access node.
- *Star* (`{x: 1}.{*}`) binds each name to the `FieldAccessNode` of
  that field against the bound value, because the value being passed
  through is not a sibling expression but a field of the element. A
  sibling ref to such a name (e.g. `y` in `{x: 1}.{*, y: x + 1}`) gets
  back that same node, as does a read of the field by name made before
  the `*`: there is one access node per producer and field.

So a `FieldAccess` appears whenever the consumer is *destructuring*
a complex-typed producer it sees as an opaque value — including
both explicit cases (`.foo` syntax, projection fields that read the
input) and the indirect sibling-ref cases above (a ref to a
`*`-expanded name, or to a shorthand field, whose built expression *is*
the access node). It does *not* appear when the consumer is reading
the whole value (a scalar consumer reading a scalar; `it`, which
lowers to a direct edge to the input's built LQP; `flatten`, a future
`sort` or a table↔struct conversion taking a struct or
table as a unit); a sibling ref to a NamedField adds no access
node of its own — it reuses whatever the field's expression built.

## Comparison across common operations

### Column pruning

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

### Common subexpression elimination (CSE)

> *"Two expressions compute the same thing — make them the same
> node."*

- **A:** *intrinsic across the whole query*. Build the BinaryExpr
  once, use it in two places. Even across operators: two
  projections that compute `upper(name)` from the same input share
  the LQP node.
- **B:** intrinsic *within* an operator (expressions are a DAG
  inside). Across operators, you'd have two physical copies — to
  share, you must hoist the expression out into its own operator
  (a "compute" operator that exposes the value as a port) and
  rewire the consumers. That's a real rewrite, not a graph-level
  identity.

This is the biggest single asymmetry between the designs.

### Predicate pushdown

> *"Move a filter through a projection that doesn't touch the
> filter's columns."*

- **A:** the filter is an operator; its predicate is a top-level
  scalar node whose leaves are access nodes reading from some
  upstream producer. Pushing the filter "below" a projection
  means the filter operator goes before the projection in the
  operator graph. The predicate's access nodes may already point
  past the projection at the upstream producer (since every node
  is globally addressable), in which case the rewrite is just
  operator reordering — no edge fix-up.
- **B:** the filter operator owns its predicate. To push past a
  projection P, you rewrite each `InputRef` in the predicate from
  `P.x` to `P.input.x` (only valid if P passes `x` through
  unmodified). Then move the filter operator below P. Mechanical,
  local.

Comparable in difficulty; B's rewrite is more rote-bookkeeping, A's
is more "the graph already says it."

### Projection elimination (drop a passthrough `.{*}`)

- **A:** remove the gatherer node; every consumer that was reading
  one of its output fields (via `FieldAccess(projection, name)`)
  gets rewritten to read the corresponding input field instead
  (`FieldAccess(projection.input, name)`). One pass over the
  consumers.
- **B:** same, but you also need to walk every expression in every
  consumer and rewrite `InputRef(P, x)` → `InputRef(P.input, x)`.
  Slightly more bookkeeping; still local.

### Equality saturation / pattern-based rewrites

> *"Apply rewrite rules like `x + 0 → x` everywhere they match."*

Take a query where `total` happens to be redundant arithmetic:

```nql
users.{*, total: price + 0}.{adults: total > 18}
```

And two rewrite rules we want to fire:

1. *Strip `+ 0`*: `BinaryExpr(+, ?expr, Lit(0)) → ?expr`.
2. *Drop a no-op projection*:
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
  constant; the projection now has a constant field; therefore
  the downstream filter can be folded") — that's two rule firings
  in two engines with a synchronization step between them, not one
  e-graph saturating to a fixpoint.

A's payoff is a single substrate that the same engine can saturate
end-to-end. B's overhead is the recurring tax of two engines and
their interop, which production planners accept because they spend
much more time on column-flow rules (where B is actively better)
than on algebraic simplification.

### Execution: where does a scalar expression run?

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

  *Implementation note:* today the actual `BinaryExpr` only
  supports operands at the same cardinality. The two broadcast
  rows are handled by inserting an explicit `LiftNode` above the
  operand that is one value per row at build time — so what the executor sees at the `BinaryExpr` is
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
  list of items, and the value projection evaluates
  `price * quantity` once per item, so both operands are fields of
  the same item: columns at the same cardinality. The
  BinaryExpr sees one column-typed input on each side —
  column+column dispatch, unambiguous iteration. `sum(...)` is
  itself a reducing operator that folds the list of items into a
  scalar per outer customer row; the surrounding
  `customer.{...}` projection sees `lifetime_spend` as a scalar.
  At no point is a single BinaryExpr asked "of these two table
  inputs, which iteration are you in?" — NQL's correlation
  primitives always route a multi-table computation through an
  operator that resolves the iteration before any scalar consumer
  reads it.

- **B (two-tier):** the BinaryExpr lives inside the projection's
  expression fields. The projection has an explicit input edge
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

## Hybrids

The line is not actually crisp; useful in-between points exist.

- **Two-tier with hoisting.** Default to two-tier, but allow an
  optimization pass to *hoist* a shared expression out of multiple
  operators into a dedicated compute operator that exposes the
  value as a port. Recovers cross-operator CSE on demand.
- **Single-tier with operator scopes.** Default to single-tier, but
  annotate each scalar node with its "home operator" (the operator
  whose row context it runs in). Recovers structural row context
  for execution and pruning.
- **Two-tier with intra-operator DAG sharing.** Expressions inside
  one operator form a DAG, not a tree, so e.g. `a + 1` referenced
  by two output fields is a single node within that operator.
  Standard practice; sidesteps the worst intra-operator
  duplication.

In practice, the question "tree or DAG inside an operator" is much
less load-bearing than "are expressions inside an operator at all."
The first-tier choice is the one this document is about.

## When to revisit this decision

Re-read the *Comparison*, *Execution*, and *Caveat* sections
before making the next call when: column-flow rewrites start
hitting the global-walk pattern (consider use-lists or a hybrid
two-tier scope), nested-table queries land and surface row-context
cases type-driven dispatch doesn't cover, or a cross-operator
CSE-heavy workload makes the single-substrate payoff (or its
absence) measurable.
