---
type: implementation
title: "Scope"
summary: "The frames, the scope and the context paired with each frame: what the LQP builder resolves a name against."
---

# Scope

How identifiers in an NQL expression resolve to the entries declared by
surrounding constructs (struct literals, struct projections, projections,
filters, pipes). The model governs building the LQP: a name resolves to
the LQP node that computes it. Execution follows the LQP's edges and
resolves no names.

What a name means to someone writing a query is in
[names](../language/names.md), [`it` and binders](../language/it-and-binders.md)
and [the enclosing context](../language/enclosing-context.md). This page
is how the builder holds it.

## Terminology

- **Entry** — a named item contributed by a construct: an LQP node (name
  + node, whose output type is the entry's type).
- **Frame** — an ordered list of entries contributed by a single construct
  (a struct's output, a struct projection's input, or the input of a projection or a filter; also the keys of a `group`, for its `into:`
  struct). A *bound-name frame* is the exception: it holds only
  a bound name ([`it` and binders](../language/it-and-binders.md)).
- **Scope** — a stack of frames flowing into a node from its lexical
  context; everything visible to the node. The top of the stack is the
  innermost frame. Scope only flows downward; a node never returns one.
- **Walk-frame resolution** — name lookup walks frames innermost to
  outermost.

A bare identifier like `customer` resolves through the ordinary
scope mechanism: a root `CatalogFrame` sits at the bottom of every
scope. A table's name resolves to a `ScanNode`; otherwise a type's
name, such as `int`, resolves to a `LiteralNode` holding that type. This
makes "what is
`customer`?" a scope question, not a parser question.

## Scope flows down, the result flows up

A node does **not** return a scope to its caller. It returns a single
result: the node's LQP. Its output type is the node's type.

Anything in the caller that needs to know "what does this node make
available" reads that result. In particular, a struct projection derives its
input frame purely from the result of visiting its input: the fields of
the input LQP's type.

This is the key asymmetry: **scope flows down (as a stack), the result
flows up.** Each frame in the scope is paired with its context, the `K`
of what is built under it; the last frame pushed has the current `K`.

A struct's output frame holds only the entries already built, so a
field sees the fields before it and none after it.

The context of a frame is the `K` of an expression placed directly in
it, which the scope records with it: `()` for the catalog, the rows of
the dot's body, `->` step, struct projection, projection, filter or `group`
argument that pushed it, and for a struct literal's or pipe's frames
the `K` they were pushed in. A name that resolves in a frame is paired
with the rows of that frame's context ([lifts](lifts.md#pairing-by-position)).

## The frames each construct pushes

| Construct | Frames pushed for what it encloses, outermost first |
| --- | --- |
| Struct literal `{…}` | An output frame, which grows as its fields are built. It is applied to nothing: `it` and every other name resolve as around it. |
| Struct projection `x.{…}` | An input frame over the element of `x`, a bound-name frame binding that element (the whole input when `x` is not a list), and an output frame. An input that is not a struct gives an input frame without names. |
| Projection `x.(e)` | An input frame and a bound-name frame, as for a struct projection. No output frame, since `e` has no siblings. |
| Filter `x[p]` | An input frame and a bound-name frame over the element being tested, for the predicate only. |
| Dot `x.body` | A bound-name frame alone, binding each immediate element of `x`. It gives no other names: the step `body` starts with is applied to `it`. |
| `xs->step` | A bound-name frame alone, binding each immediate element of `xs`, as a dot does for the step its body starts with. A list literal step `xs->[…]` has the frames of a projection. |
| Pipe `x \| e` | A bound-name frame alone, binding `x` as a whole. It gives no names and no rows. |
| `group`'s `by:` struct | The frames of a struct projection over the grouped element. |
| `group`'s `into:` struct | The frames of a struct projection over the group's key, with a second input frame inside the key's: one over the group's elements, `value`, that takes its rows from the key, and a bound-name frame above it binding the group's elements. |
| Aggregates, `flatten`, operators, literals, list literals, field access | None: they pass the scope to their children unchanged, so a list literal's elements, unlike a struct's fields, do not see each other. |

`x.{…}`, `x.(e)` and `x.f` are dots whose body starts with that step:
the dot's bound-name frame is pushed first and the step's frames above
it. A bracket `x[p]` is not a dot.

When the element a projection step applies to may be null, `x` being one
optional value per row of `K` or a list with optional elements, the step's
frames are built over `x!`, the value read as present (a
`CastNode` that shows as a written `!` does, with the source span
of the step, which is what reads `x` as present): `it` and the fields have the types of a present value. A body that
does not read `it` or a field adds no `x!`. A filter's frames are built over
the elements as they are, and a step on an optional list adds no `x!`: its
`?` is on the list's axis, which the body keeps, and its elements are
present, so its frames are built over the list as it is.

A bound-name frame sits above the input frame of its element, so a
bound name is found before the element's fields. Frames that a step
pushed are gone after it: the next step's input frame is derived from
the step's result, so names do not walk through to the frames of an
earlier step.

## Build and execution

- **Build** — `visit` returns the node's LQP, which carries its type; it
  may push frames onto scope when descending into a struct or another
  scoped construct. Failure modes (an annotation error): a name not in
  scope, operands of the wrong type.
- **Execution** walks the LQP and has no scope: every name is already an
  edge to the node it resolved to, so a name that was built cannot be
  missing at run time. Failure modes: execution errors (division by zero,
  etc.).

## Example: scope flow

Worked example: `{x: 1, y: 2}.{a: x + y}.{b: a * 2}`. Scope at the top
level is `P = []`. Solid arrows are scopes flowing down.
Nothing flows back up — each node simply returns its LQP.

```mermaid
flowchart TD
    OP["OUTER_PROJ<br/>({x:1,y:2}.{a:x+y}).{b: a*2}"]
    MP["MIDDLE_PROJ<br/>{x:1,y:2}.{a: x+y}"]
    SL["STRUCT_LIT<br/>{x:1, y:2}"]
    BX1["Function<br/>x + y"]
    BX2["Function<br/>a * 2"]

    OP -- "scope = P" --> MP
    MP -- "scope = P" --> SL
    SL -- "scope = [*P, F_xy_growing]" --> SLfields["x:1, then y:2"]
    MP -- "scope = [*P, F_xy_input, F_a_growing]" --> BX1
    OP -- "scope = [*P, F_a_input, F_b_growing]" --> BX2

    classDef node fill:#eef,stroke:#558,stroke-width:1px
    classDef expr fill:#efe,stroke:#585,stroke-width:1px
    class OP,MP,SL node
    class BX1,BX2,SLfields expr
```

Note that the outer struct projection's scope contains only its input
frame (`F_a_input` from the middle struct projection's type), its bound-name
frame and its own growing output frame. `F_xy_input` is not present — it does not leak
across the middle struct projection. So `{x:1}.{a: x+1}.{b: x}` is an
annotation error: `x` is not in scope inside the last step. In
`{x:1}.({a: x+1}.{b: x})`, `x` is in scope.

The diagram leaves out the bound-name frames.
