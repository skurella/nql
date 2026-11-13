# Scope

How identifiers in an NQL expression resolve to the entries declared by
surrounding constructs (struct literals, projections, value projections,
filters, pipes). The same model governs both annotation (resolving a name
to a field definition) and execution (resolving a name to a value).

> **Scope of this document.** Tables, `ordered_table`, relationships
> and per-row scope (`.rel`), wildcard projection (`*`) semantics
> beyond the current skip-already-seen rule, and frame aliasing /
> qualified lookup (the `as`-label mechanism in the language spec, e.g.
> `combined.all_time_best`) are **not currently supported** and will
> be specified here when they land.

## Terminology

- **Entry** — a named item contributed by a construct. At annotation time
  an entry is a field definition (name + type); at execution time an entry
  is a value (name + value).
- **Frame** — an ordered list of entries contributed by a single construct
  (a struct literal body, a projection's output / input, or the input
  of a value projection or a filter). A pipe's frame is the exception:
  it holds only `it`.
- **Scope** — a stack of frames flowing into a node from its lexical
  context; everything visible to the node. The top of the stack is the
  innermost frame. Scope only flows downward; a node never returns one.
- **Walk-frame resolution** — name lookup walks frames innermost to
  outermost. A single-line policy knob: tightening this (e.g. requiring
  `^x` for outer references) does not change the scope plumbing.

## What a node contributes

A node does **not** return a scope to its caller. It returns a single
**phase-specific result**:

- At annotation, the result is the node's type (e.g. a `StructType` for
  a struct literal or projection, a scalar type otherwise).
- At execution, the result is the node's value.

Anything in the caller that needs to know "what does this node make
available" reads that result. In particular, a projection derives its
input frame from the result of visiting its input, lifted to the
enclosing row (below) — at annotation
that means walking the struct type's fields, at execution it means
walking the produced dict's entries. The shape of the recursion is
identical in both phases.

This is the key asymmetry: **scope flows down (as a stack), the result
flows up.** Sibling expressions in a body do not see each other's
entries via "child scope plumbing" — they see them because the enclosing
body mutates a shared frame in the scope it passes to each sibling.

## Invariants

These apply uniformly to annotation and execution.

- Within a single body, an item sees only the items lexically before
  it. `{a: 1, b: a + 1}` is fine; `{b: a + 1, a: 1}` is a compile-time
  error — `a` is not yet declared when `b` is checked. Mechanically,
  this falls out of the frame discipline: a frame contains only entries
  whose phase has completed on them (annotated at annotation, materialized
  at execution), so a forward-referenced sibling is simply not in the
  frame yet.
- Resolution walks innermost to outermost. The policy is isolated;
  changing it does not touch scope construction.
- Within a sequential body, the active frame is mutated in place as
  siblings complete. Later siblings see the mutations because the scope
  list passed to each child holds a reference to the same frame. A
  sibling denotes the item as the body stores it, lifted to the body's
  rows.
- A struct literal extends scope with one growing frame for its body. A
  projection extends scope with two frames: an *input frame* (derived
  from the result of visiting the input expression) and a growing
  *output frame*. Both frames are visible inside item expressions via
  walk-frame. A bare item `a.{x}` is shorthand for `a.{x: x}`, so its
  name resolves by the same walk as any other name. Only `*` is
  structural — it reads the input frame's fields directly. The input
  need not be a struct: a non-struct input frame contributes no names,
  and `*` over it is an annotation error.
- A projection, value projection, filter or `group` nested in a row is
  evaluated once per enclosing row: its input is lifted to that row (the
  innermost enclosing input frame's cardinality) before its items,
  expression, predicate or keys are visited. So a value of an enclosing
  row is that row's value: in `students.{x: results.{n: name}}`, `n` is
  the current student's name.
- A catalog name is the whole table wherever it appears, unrelated to
  any row or to another reference to it: only values reached through
  input frames, `it` and siblings are a row's own. So
  `courses.{n: count(courses)}` is the number of courses and
  `students.cohort + students.cohort` does not pair the two lists. A
  single struct nested in a row becomes one copy per row.
- A filter extends scope only for its predicate. It requires an input
  with an axis beyond the enclosing row — a value of the current row is
  one value, so `students.{x: it[true]}` is an annotation error — and
  pushes an input frame derived from
  that input, like a projection without an output frame. Filters do not
  contribute entries visible to later expressions.
- A value projection `x.(e)` evaluates `e` per element of `x`. `e` sees
  what an item of `x.{…}` sees — an input frame derived from `x`, then the outer
  frames — but there is no output frame, since there are no siblings.
  The result is `e`'s value fitted to `x`'s rows like a projection item
  (the value itself when `x` is not a list): a row-independent value is
  repeated per row and a nested list stays nested, so `courses.(lectures)`
  is a list of lists.
- `it` is bound by the innermost projection, value projection, filter or
  pipe: inside a projection body (a `group` `by:` body included) or a
  value projection, the current element of the input (the whole input
  when it is not a list); inside a filter predicate, the element being tested; inside a
  pipe's body as below. It is bound
  whether or not the element is a struct (`students.cohort[it >= 2024]`),
  and the innermost binding wins; a struct literal does not
  rebind it. `it` is a reserved word — it cannot name a field or a
  function — and using it outside any projection body, value projection,
  filter predicate or pipe body is an annotation error. To reach an outer `it` from a nested body, bind it to
  a sibling first: `courses.{c: it, x: lectures.{t: c.title}}`.
- A pipe `x | e` visits `x` in the current scope, then evaluates `e` once
  with one extra frame that binds only `it`, to `x` as a whole: all its
  list levels, not an element. The frame contributes no names and no
  rows, so names in `e` resolve and aggregates fold exactly as they would
  without the pipe: `courses.{n: lectures | count(it)}` is
  `courses.{n: count(lectures)}`. The pipe's result is `e`'s; at
  execution `x` is evaluated only when `e` reads `it`.
- `group(x, by: {…})` derives a new struct-typed table from `x`. Its `by:`
  body is scoped exactly like the body of `x.{…}`: an input frame for the
  grouped element plus a growing output frame. The result's fields are the key
  fields plus `value`, so later projections see only those names; non-key
  input fields are available only under `value`.
- An aggregate (`count(x)`, `sum(x)`, `min(x)`, `max(x)`, `avg(x)`,
  `any(x)`, `all(x)`) does
  **not** push any scope frame. Its operand is visited in the current
  scope. For example, `count(lectures)` can resolve `lectures` inside
  `courses.{lecture_count: count(lectures)}` because the surrounding
  projection has already pushed the `courses` input frame; top-level
  `count(lectures)` is still out of scope. The cardinality of the
  innermost input frame (projection, value projection, filter predicate
  or `by:` body; `()` when there is none) determines the
  aggregate's result cardinality: the aggregate folds every operand axis
  it does not share with that frame.
- Literals, arithmetic, unary, aggregate, field access, and field
  reference expressions pass scope to their children unchanged.
- Names visible *across* a projection or value projection boundary are
  bounded by the input expression's result — there is no automatic walk-through to
  grandparent frames. If you want such a name to remain visible, plumb
  it through.

## The two phases

Annotation and execution apply the same primitives; they differ only in
*what* populates a frame.

- **Annotation** — `visit` returns the node's type; may push frames onto
  scope when descending into a body. Failure modes: name not in scope,
  type error.
- **Execution** — `visit` returns the node's value; may push frames onto
  scope when descending into a body. Failure modes: runtime errors
  (division by zero, etc.). By construction, a name that annotated
  cannot be missing at runtime — both phases push and walk the same
  frames.

## Example: scope flow

Worked example: `{x: 1, y: 2}.{a: x + y}.{b: a * 2}`. Scope at the top
level is `P = []`. Solid arrows are scopes flowing down.
Nothing flows back up — each node simply attaches its type (annotation)
or yields its value (execution). The shape is identical at both phases;
only the contents of each frame differ (`FieldDef`s vs. values).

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
frame (`F_a_input` from the middle projection's type) and its own
growing output frame. `F_xy_input` is not present — it does not leak
across the middle projection. So `{x:1}.{a: x+1}.{b: x}` would error at
annotation: `x` is not in scope inside the outer projection.

## Core primitives (pseudocode)

```python
type Frame = list[Entry]   # FieldDef at annotation; (name, value) at execution
type Scope = list[Frame]

def resolve(scope: Scope, name: str) -> Entry | None:
    for frame in reversed(scope):          # innermost → outermost
        for entry in frame:
            if entry.name == name:
                return entry
    return None

def visit(node, scope: Scope) -> Result:
    # Returns the phase-specific result (type at annotation, value at
    # execution). Scope is not returned.
    match node:
        case Literal | Arithmetic | FieldAccess | FieldRef:
            return ... # uses scope, contributes nothing

        case NameRef("it"):
            return innermost_it_binding(scope)       # error when there is none

        case StructLiteral(fields):
            frame = Frame()
            inner = [*scope, frame]
            for f in fields:
                child_result = visit(f.expr, inner)
                frame.append(Entry(f.name, child_result))   # mutated in place
            return frame_to_result(frame)                   # struct type / value

        case Projection(input, items):
            input_result = lift_to_row(visit(input, scope), scope)
            input_frame = frame_of(input_result)            # pure function; also binds `it`
            output_frame = Frame()
            inner = [*scope, input_frame, output_frame]
            for item in items:
                child_result = visit(item.expr, inner)
                output_frame.append(Entry(item.name, child_result))
            return frame_to_result(output_frame)            # struct type / value

        case ValueProjection(input, expr):
            input_result = lift_to_row(visit(input, scope), scope)
            input_frame = frame_of(input_result)            # as in Projection
            return visit(expr, [*scope, input_frame])       # value per element

        case Filter(input, predicate):
            input_result = lift_to_row(visit(input, scope), scope)
            predicate_frame = frame_of(input_result)        # also binds `it`
            predicate_scope = [*scope, predicate_frame]
            visit(predicate, predicate_scope)
            return filter_result(input_result)

        case Pipe(input, body):
            input_result = visit(input, scope)              # at execution, only if `it` is read
            return visit(body, [*scope, PipeFrame(it=input_result)])  # binds only `it`

        case Call("group", [input], by=keys):
            input_result = lift_to_row(visit(input, scope), scope)
            input_frame = frame_of(input_result)            # as in Projection
            output_frame = Frame()
            inner = [*scope, input_frame, output_frame]
            for it in keys:
                child_result = visit(it.expr, inner)
                output_frame.append(Entry(it.name, child_result))
            return group_result(input_result, frame_to_result(output_frame))
```

`lift_to_row` lifts the input to the enclosing row (see Invariants).
`frame_of` and `frame_to_result` are phase-specific projections of the
shared `Result` type — at annotation they go through `StructType.fields`,
at execution they go through dict entries. `filter_result` keeps the
input's value shape but mints a fresh alignment for the filtered axis, so
later expressions cannot assume the filtered rows are aligned with the
unfiltered input. `group_result` similarly mints a fresh grouped axis
and a fresh nested `value` axis. The recursion shape itself is identical.
