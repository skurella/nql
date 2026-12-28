---
type: implementation
title: "How names become edges"
summary: "A name lowers to the node it resolved to: a direct edge for a sibling field, and a `FieldAccessNode` for a field of an input."
---

# How names become edges

The LQP builder resolves each name against the [scope](scope.md) and
puts an edge of the [LQP](lqp.md) in its place; execution resolves no
names.

## An example

In the plan of `{a: 1}.{b: a, c: b + 2}`
([diagram](lqp.md#single-tier)):

- `b: a` is a `NamedField` whose `expr` is a `NameRef("a")`.
  When the builder visits this `NameRef` it walks the scope and
  finds `a` in the struct projection's `input_frame`, which holds the
  already-built `Struct`. It lowers the name to a
  `FieldAccessNode(struct, "a")` with that LQP as producer. The
  builder makes one access node per producer and field, however the
  query reads the field (a name, `it.a`, `.a`, `*`). The reads `group`
  builds itself are its own nodes.
- Visiting `b: a` also enters `b` into the struct projection's
  `output_frame`, bound to the LQP just built for it: that
  `FieldAccessNode(struct, "a")`.
- When `c: b + 2` is built, the inner `NameRef("b")` walks
  scope, hits the output_frame, and gets back the
  *same* `FieldAccessNode(struct, "a")`.
  That's why `Function.left` and the struct's `b:` point at one shared
  node in the diagram: shared by construction, via the frames holding
  LQP nodes plus the builder's one access node per producer and field.
- `Lit(2)` is consumed whole (no destructuring), so
  `Function.right` references it directly without a wrapper.

## Where a field is read from

The builder finds the parent LQP, which lifts and a projection's
[input](lqp.md#a-projection-holds-its-input-and-one-value) take, in the
context of the last frame pushed on the scope ([scope](scope.md)): it is the
context's input (a donor, for an `into:` struct), and there is none
outside every projection, filter and `group` argument. When it
lowers a projection `xs->(e)`, it first builds `xs`, then builds `e` in a
context whose input is `xs`'s LQP, and holds that input and `e`'s LQP in
a `ProjectionNode`, one value per element of `xs`. When `xs`'s elements
are themselves lists, the context is the first axes of `xs`, fewer
than all of them: its `depth`. A struct projection
`x.{…}` is lowered as `x.({…})`. A `->` step that gives a list per element
is then wrapped in a `FlattenNode`
([operator cardinality](operator-cardinality.md)). Each AST node
is built exactly once; a name that resolves to a field of an input
frame's element lowers to `FieldAccessNode(input, field)` over the
LQP held by the input frame *that resolved the name* — the innermost
input, or an enclosing struct projection's, projection's or filter's
input when the name comes from an outer frame
(`title` in `courses->{x: labs->{t: title}}`).

A name that resolves in a frame whose context is shorter than the
current one is wrapped in a `LiftNode`
([lifts](lifts.md#pairing-by-position)).

A step after a filter reads the filter: for
`customers[age >= 30]->{name}`, the predicate's `age` reference lowers to
`FieldAccess(customers, "age")`; the struct projection above the filter then
reads `FieldAccess(filter, "name")`, so consumers above the filter are
wired to the filtered value.

## When a `FieldAccessNode` appears

Inside a struct, sibling references
resolve through the growing output frame ([scope](scope.md)).
What the frame holds depends on the kind of field that introduced
the name:

- A *NamedField* (`b: a + 1` in a struct projection, or `{a: 1, b: a + 1}`'s
  `a` in a struct literal) binds its name to the producer's built
  LQP. A later sibling ref lowers to that LQP — so you get a direct
  edge to the same node, no access wrapper, even from inside a nested
  struct projection.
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
both explicit cases (`.foo` syntax, struct projection fields that read the
input) and the indirect sibling-ref cases above (a ref to a
`*`-expanded name, or to a shorthand field, whose built expression *is*
the access node). It does *not* appear when the consumer is reading
the whole value (a scalar consumer reading a scalar; `it`, which
lowers to a direct edge to the input's built LQP; `flatten`, a future
`sort` or a table↔struct conversion taking a struct or
table as a unit); a sibling ref to a NamedField adds no access
node of its own — it reuses whatever the field's expression built.

## `group` and the pipe

`group` assembles its output rows with a `StructNode`, one per row of
the `GroupByNode`: the fields of `key`, then `value`, or the fields of
`into:` when it is given; with no fields, the struct `{}` lifted to
the groups. A function argument's struct is a
`StructNode` with no projection: `by:` is one per element, and `into:`
one per group's `key`: `it` is the group node's `value` field, a field of the
group's elements is a field access of that, a list per group, and a key
field is a field access of `key`.

A pipe `x | e` has no node of its own: its LQP is `e`'s, and
`x`'s LQP is in the plan only when `e` reads the bound name.
