---
type: implementation
title: "Single-tier or two-tier"
summary: "The two plan shapes that were considered, side by side: where a scalar expression such as `b + 2` lives."
---

# Single-tier or two-tier

The [LQP](lqp.md) is single-tier. This page records the design space
that was considered, since the comparison stays useful for the
[follow-up questions](lqp.md#follow-up).

Take `{a: 1}.{b: a, c: b + 2}`.

Both designs agree on the operator graph: there is a struct-producing
operator and a struct projection operator above it, connected by a single
input edge. They differ on where the BinaryExpr `b + 2` sits.

## Design A: single-tier DAG ("expressions are operators")

This is the LQP as built: [LQP](lqp.md#single-tier) describes it and
shows the plan of this query.

## Design B: two-tier (operators contain row expressions)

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
  reads from the operator's input, not from the struct projection's own
  `b` field. (Aliasing `b` against `a` is observed via name; the
  shared underlying value is the input's `a` port.)

## Worked example, side by side

`{a: 1, b: a + 1}.{c: b * 2}`.

| Concept | Design A (single-tier) | Design B (two-tier) |
| --- | --- | --- |
| `Lit(1)`, `Lit(2)` | top-level nodes | leaves of expression trees inside their operator |
| `a + 1` (inside the struct) | top-level `BinaryExpr`; `left` points at the same node `a` is bound to (`Lit(1)`), `right = Lit(1)`. *No `FieldAccess` here* — `a` is a sibling in the same struct, resolved through the growing frame to its bound node directly. | expression node *inside* the inner struct, refs `Lit(1)` (no input ports) |
| `b * 2` (inside the outer struct projection) | top-level `BinaryExpr`; `left = FieldAccess(struct, "b")` because `b` is a field of the struct projection's *input* struct (a different operator), `right = Lit(2)` | expression node *inside* the struct projection, refs `InputRef(b)` |
| Inner struct | gathers `a → Lit(1)`, `b → BinExpr(Lit(1), Lit(1))` (after sibling-ref resolution) | owns expressions for `a` and `b`; expressions reference each other intra-operator |
| Outer struct projection | gathers `c → BinExpr(FieldAccess(struct, "b"), Lit(2))` | owns expression for `c`, which `InputRef(b)`s the struct's port `b` |

In design A every BinaryExpr is poke-able from the outside. In design
B the expression for `b * 2` is encapsulated by the struct projection;
nothing outside the struct projection can hold a pointer to it.

[How names become edges](name-lowering.md) says when design A has a
`FieldAccess` and when it has a direct edge.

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
The first-tier choice is the one this page is about.

## When to revisit this decision

Re-read [the comparison of rewrites](rewrites-compared.md), its
[execution section](rewrites-compared.md#execution-where-does-a-scalar-expression-run)
and [NQL is not SQL](nql-is-not-sql.md) before making the next call when: column-flow rewrites start
hitting the global-walk pattern (consider use-lists or a hybrid
two-tier scope), nested-table queries land and surface row-context
cases type-driven dispatch doesn't cover, or a cross-operator
CSE-heavy workload makes the single-substrate payoff (or its
absence) measurable.
