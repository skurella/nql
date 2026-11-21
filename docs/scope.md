# Scope

How identifiers in an NQL expression resolve to the entries declared by
surrounding constructs (struct literals, projections, value projections,
filters, pipes). The same model governs both building the LQP (resolving
a name to the LQP node that computes it) and execution (resolving a name
to a value).

> **Scope of this document.** Tables, `ordered_table`, relationships
> and per-row scope (`.rel`), wildcard projection (`*`) semantics
> beyond the current skip-already-seen rule, and frame aliasing /
> qualified lookup (the `as`-label mechanism in the language spec, e.g.
> `combined.all_time_best`) are **not currently supported** and will
> be specified here when they land.

## Terminology

- **Entry** — a named item contributed by a construct. At build time an
  entry is an LQP node (name + node, whose output type is the entry's
  type); at execution time an entry is a value (name + value).
- **Frame** — an ordered list of entries contributed by a single construct
  (a struct literal body, a projection's output / input, or the input
  of a value projection or a filter; also the keys of a `group`, for its
  `into:` body). A *bound-name frame* is the exception: it holds only
  a bound name (below).
- **Scope** — a stack of frames flowing into a node from its lexical
  context; everything visible to the node. The top of the stack is the
  innermost frame. Scope only flows downward; a node never returns one.
- **Walk-frame resolution** — name lookup walks frames innermost to
  outermost. A single-line policy knob: tightening this (e.g. requiring
  `^x` for outer references) does not change the scope plumbing.

## What a node contributes

A node does **not** return a scope to its caller. It returns a single
**phase-specific result**:

- At build time, the result is the node's LQP. Its output type is the
  node's type: an `NqlType`, whose element is a `StructType` for a struct
  literal or projection and a scalar type otherwise.
- At execution, the result is the node's value.

Anything in the caller that needs to know "what does this node make
available" reads that result. In particular, a projection derives its
input frame purely from the result of visiting its input — at build time
that means walking the fields of the input LQP's type, at execution it means
walking the produced dict's entries. The shape of the recursion is
identical in both phases.

This is the key asymmetry: **scope flows down (as a stack), the result
flows up.** Sibling expressions in a body do not see each other's
entries via "child scope plumbing" — they see them because the enclosing
body mutates a shared frame in the scope it passes to each sibling.

## Invariants

These apply uniformly to building the LQP and to execution.

- Within a single body, an item sees only the items lexically before
  it. `{a: 1, b: a + 1}` is fine; `{b: a + 1, a: 1}` is a compile-time
  error — `a` is not yet declared when `b` is checked. Mechanically,
  this falls out of the frame discipline: a frame contains only entries
  whose phase has completed on them (built at build time, materialized
  at execution), so a forward-referenced sibling is simply not in the
  frame yet.
- Resolution walks innermost to outermost. The policy is isolated;
  changing it does not touch scope construction.
- A name denotes the whole value it resolves to. **A name is paired with
  the rows of the context of the frame it resolves in**, and with nothing
  deeper: over the rest of the enclosing context `K` (the rows the
  expression is evaluated for: the input cardinality of the innermost
  input frame, `()` when there is none) it is broadcast, the same value
  in every row. The context of a frame is the `K` of an
  expression placed directly in it: `()` for the catalog, the input's
  cardinality for an input frame, and for any other frame that of the
  nearest input frame beneath it. So a field of an outer current element
  is that element's field (in `students.{name, x: results.{n: name}}`,
  `n` is the current student's name), while a table named inside a
  projection over itself is the whole table (`courses.{n: count(courses)}`
  is 3 per course). Inside `K`, every expression's cardinality starts
  with `K`.
- Within a sequential body, the active frame is mutated in place as
  siblings complete. Later siblings see the mutations because the scope
  list passed to each child holds a reference to the same frame.
- A struct `{…}` is applied to an input. A projection `x.{…}`
  applies it to each element of `x`; a function argument (`group`'s
  `by:` and `into:`) is applied to what the function chooses; a struct
  literal is a struct applied alone, once per row of `K`, to `{}`. A struct
  extends scope with three frames: an *input frame* (derived from the
  result of visiting the input expression), a bound-name frame (below)
  and a growing *output frame*. Applied alone, a struct has no input
  frame, and a bound-name frame, binding `{}`, only when a binder is
  written. All are visible inside item expressions via walk-frame. A bare
  item `a.{x}` is shorthand for `a.{x: x}`, so its name resolves by the
  same walk as any other name. Only `*` is structural — it reads the
  input frame's fields directly, and applied alone it expands `{}`'s,
  none. The input need not be a struct: a non-struct input frame
  contributes no names, and `*` over it is an annotation error.
- A filter extends scope only for its predicate. It requires an input
  longer than the enclosing context `K` (a list in each row) and a
  predicate that is one bool per element, and pushes an input frame derived from
  that input, like a projection without an output frame. Filters do not
  contribute entries visible to later expressions.
- A value projection `x.(e)` evaluates `e` per element of `x`. `e` sees
  what an item of `x.{…}` sees — an input frame derived from `x`, then the outer
  frames — but there is no output frame, since there are no siblings.
  The result is `e`'s value per element of `x`, like a projection item
  (the value itself when `x` is not a list): a row-independent value is
  repeated per row and a nested list stays nested, so `courses.(lectures)`
  is a list of lists.
- A bound-name frame binds a **bound name** to its bound value. A
  projection, a value projection, a filter and a `group` argument push
  one above their input frame, and a pipe pushes one alone. The bound
  value is: inside a projection body (a `group` `by:` body included) or a
  value projection, the current element of the input (the whole input
  when it is not a list); inside a filter predicate, the element being
  tested; inside a pipe's body as below; inside a `group` `into:` body,
  the group's elements (below). It is bound whether or not the
  element is a struct (`students.cohort[it >= 2024]`); a struct literal
  binds only a written binder, to `{}`, never `it`. The bound name
  is `it`, or `c` when a **binder** `c =>` is written at the start of a
  struct or a value projection's body, a filter predicate or a
  pipe's body (`courses.{c => …}`, `group(x, by: {…}, into: {g => …})`,
  `{c => …}`, `courses.(c => …)`, `results[r => …]`, `x | xs => …`).
  A binder still lets the element's fields resolve by name.
  - A bound name is looked up in its frame, before the element's
    fields. A binder's name is found from a nested step too, like any name
    of an outer frame: `courses.(c => lectures.{t: c.title})` reads each
    course's title, paired with its lectures. A name of an inner frame (an
    inner binder, a field of the inner element, a sibling) hides it.
  - `it` is a reserved word — it cannot name a field or a function.
    `it =>` is the same as no binder. `it` names nothing when the innermost
    bound-name frame has a binder with another name: in
    `courses.(c => it.title)` it is an annotation error, while an inner
    step without a binder binds it again
    (`courses.(c => lectures.{w: it.week})`). Using it outside any
    projection, function argument, value projection, filter
    predicate or pipe body is an annotation error.
  - Without a binder, an outer element is reached through a sibling:
    `courses.{c: it, x: lectures.{t: c.title}}`.
- A pipe `x | e` visits `x` in the current scope, then evaluates `e` once
  with one extra frame that binds only its bound name (`it`, or `xs` in
  `x | xs => e`), to `x` as a whole: all its list levels, not an element.
  A pipe binder's body ends at the next `|`. The frame contributes no names and no
  rows, so names in `e` resolve and aggregates fold exactly as they would
  without the pipe: `courses.{n: lectures | count(it)}` is
  `courses.{n: count(lectures)}`. The pipe's result is `e`'s; at
  execution `x` is evaluated only when `e` reads the bound name.
- `group(x, by: {…})` derives a new struct-typed table from `x`. Its `by:`
  body is scoped exactly like the body of `x.{…}`: an input frame for the
  grouped element plus a growing output frame. The result's fields are the key
  fields plus `value`, so later projections see only those names; non-key
  input fields are available only under `value`.
- `group(x, by: {…}, into: {…})` replaces `value` with the fields of
  `into:`. The `into:` body is scoped like the body of a projection over
  the group's key, with a second input frame inside the key's: one over
  the group's elements, `value`, that takes its rows from the key, and a
  bound-name frame above it, so `it` (or the binder's name, `g` in
  `into: {g => …}`) is the group's elements and each of their fields is a
  list. So it is
  evaluated once per group: the key
  fields are in scope by name and kept in the output before `into:`'s,
  `it` is the group's elements, the elements' fields are lists by name,
  `*` expands them, and aggregates fold the group
  (`into: {n: count(it), total: sum(amount)}`). Leaving `into:` out is
  `into: {value: it}`.
- An aggregate (`count(x)`, `sum(x)`, `min(x)`, `max(x)`, `avg(x)`,
  `any(x)`, `all(x)`) does
  **not** push any scope frame. Its operand is visited in the current
  scope. For example, `count(lectures)` can resolve `lectures` inside
  `courses.{lecture_count: count(lectures)}` because the surrounding
  projection has already pushed the `courses` input frame; top-level
  `count(lectures)` is still out of scope. The aggregate's result is at
  the enclosing context `K`, the cardinality of the innermost input
  frame's rows (projection, value projection, filter predicate, `by:` or `into:` body; `()`
  when there is none): the aggregate folds every axis of its operand
  past `K`, and there must be at least one.
- Literals, arithmetic, unary, aggregate, `flatten`, field access, and
  field reference expressions pass scope to their children unchanged.
- Names visible *across* a projection or value projection boundary are
  bounded by the input expression's result — there is no automatic walk-through to
  grandparent frames. If you want such a name to remain visible, plumb
  it through.

## The two phases

Building the LQP and execution apply the same primitives; they differ
only in *what* populates a frame.

- **Build** — `visit` returns the node's LQP, which carries its type; may
  push frames onto scope when descending into a body. Failure modes (an
  annotation error): name not in scope, type error.
- **Execution** — `visit` returns the node's value; may push frames onto
  scope when descending into a body. Failure modes: runtime errors
  (division by zero, etc.). By construction, a name that was built
  cannot be missing at runtime — both phases push and walk the same
  frames.

## Example: scope flow

Worked example: `{x: 1, y: 2}.{a: x + y}.{b: a * 2}`. Scope at the top
level is `P = []`. Solid arrows are scopes flowing down.
Nothing flows back up — each node simply returns its LQP (build)
or yields its value (execution). The shape is identical at both phases;
only the contents of each frame differ (LQP nodes vs. values).

```mermaid
flowchart TD
    OP["OUTER_PROJ<br/>({x:1,y:2}.{a:x+y}).{b: a*2}"]
    MP["MIDDLE_PROJ<br/>{x:1,y:2}.{a: x+y}"]
    SL["STRUCT_LIT<br/>{x:1, y:2}"]
    BX1["BinaryExpr<br/>x + y"]
    BX2["BinaryExpr<br/>a * 2"]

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

Note that the outer projection's scope contains only its input
frame (`F_a_input` from the middle projection's type), its bound-name
frame and its own growing output frame. `F_xy_input` is not present — it does not leak
across the middle projection. So `{x:1}.{a: x+1}.{b: x}` is an
annotation error: `x` is not in scope inside the outer projection.

## Core primitives (pseudocode)

```python
type Frame = list[Entry]   # (name, LQP node) at build; (name, value) at execution
type Scope = list[Frame]

def resolve(scope: Scope, name: str) -> Entry | None:
    for frame in reversed(scope):          # innermost → outermost
        for entry in frame:
            if entry.name == name:
                return entry
    return None

def visit(node, scope: Scope) -> Result:
    # Returns the phase-specific result (LQP at build, value at
    # execution). Scope is not returned.
    match node:
        case Literal | Arithmetic | FieldAccess | FieldRef:
            return ... # uses scope, contributes nothing

        case NameRef(name):
            return resolve(scope, name)              # bound names included; `it` only innermost

        case StructLiteral(fields, binder):                # a struct applied alone, to `{}`
            frames = [BoundNameFrame(binder, unit())] if binder not in (None, "it") else []  # binds only a binder other than `it`, to `{}`
            return visit_struct(fields, [*scope, *frames])

        case Projection(input, StructLiteral(fields, binder)):
            input_result = visit(input, scope)
            input_frame = frame_of(input_result)            # pure function; the element's fields
            bound_name_frame = BoundNameFrame(bound_name(binder), input_result)  # the binder's name, or `it`
            return visit_struct(fields, [*scope, input_frame, bound_name_frame])

        case ValueProjection(input, expr, binder):
            input_result = visit(input, scope)
            input_frame = frame_of(input_result)
            bound_name_frame = BoundNameFrame(bound_name, input_result)  # binds the binder's name, or `it`
            return visit(expr, [*scope, input_frame, bound_name_frame])  # value per element

        case Filter(input, predicate, binder):
            input_result = visit(input, scope)
            predicate_frame = frame_of(input_result)
            bound_name_frame = BoundNameFrame(bound_name, input_result)  # binds the binder's name, or `it`
            predicate_scope = [*scope, predicate_frame, bound_name_frame]
            visit(predicate, predicate_scope)
            return filter_result(input_result)

        case Pipe(input, body, binder):
            input_result = visit(input, scope)              # at execution, only if its name is read
            return visit(body, [*scope, BoundNameFrame(bound_name, input_result)])  # binds only that

        case Call("group", [input], by=keys, into=into):
            input_result = visit(input, scope)
            input_frame = frame_of(input_result)            # as in Projection
            key_scope = [*scope, input_frame, BoundNameFrame(bound_name(keys.binder), input_result)]
            key = visit_struct(keys.fields, key_scope)
            groups = group_result(input_result, key)        # {key, value}
            key_frame = frame_of(groups.key)
            if into is None:                                # into: {value: it}
                return frame_to_result(Frame(key_frame.entries + [Entry("value", groups.value)]))
            elements_frame = frame_of(groups.value, donor=groups.key)  # fields as lists
            # `it`, or the binder's name
            elements_name = BoundNameFrame(bound_name(into.binder), groups.value)
            into_scope = [*scope, key_frame, elements_frame, elements_name]
            into_result = visit_struct(into.fields, into_scope)
            return frame_to_result(Frame(key_frame.entries + into_result.entries))


def visit_struct(fields, scope: Scope) -> Result:
    output_frame = Frame()
    inner = [*scope, output_frame]
    for field in fields:
        child_result = visit(field.expr, inner)
        output_frame.append(Entry(field.name, child_result))  # mutated in place
    return frame_to_result(output_frame)                    # struct type / value
```

`frame_of`, `frame_to_result` and `unit` (`{}`, once per row of the
context) are phase-specific projections of the
shared `Result` type — at build time they go through the fields of the
LQP's `StructType`, at execution they go through dict entries. `filter_result` keeps the
input's value shape but mints a fresh alignment for its last axis
because the row set changes. `group_result` similarly mints a fresh
grouped alignment and a fresh nested `value` alignment. The recursion shape itself is identical.
