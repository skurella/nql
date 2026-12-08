---
type: implementation
title: "NQL is not SQL"
summary: "NQL's values nest, so the conventions of SQL planners do not decide the shape of its plan."
---

# NQL is not SQL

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
- A struct projection produces a struct, but a struct field can in turn
  be the input to another struct projection.

So in NQL, "operator-shaped" vs "expression-shaped" isn't a clean
syntactic partition the way it is in SQL — it's a property of the
*type* of a value. Both the [single-tier and two-tier designs](single-tier-or-two-tier.md) have to answer questions SQL planners never have to;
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
