# Scope

How identifiers in an NQL expression resolve to the entries declared by
surrounding constructs (struct literals, projections, value projections,
filters, pipes). The model governs building the LQP: a name resolves to
the LQP node that computes it. Execution follows the LQP's edges and
resolves no names.

> **Scope of this document.** Tables, `ordered_table`, and wildcard projection (`*`) semantics
> beyond the current skip-already-seen rule are **not currently supported** and will
> be specified here when they land.

## Terminology

- **Entry** — a named item contributed by a construct: an LQP node (name
  + node, whose output type is the entry's type).
- **Frame** — an ordered list of entries contributed by a single construct
  (a struct's output, a projection's input, or the input of a value
  projection or a filter; also the keys of a `group`, for its `into:`
  struct). A *bound-name frame* is the exception: it holds only
  a bound name (below).
- **Scope** — a stack of frames flowing into a node from its lexical
  context; everything visible to the node. The top of the stack is the
  innermost frame. Scope only flows downward; a node never returns one.
- **Walk-frame resolution** — name lookup walks frames innermost to
  outermost. A single-line policy knob: tightening this (e.g. requiring
  `^x` for outer references) does not change the scope plumbing.

## What a node contributes

A node does **not** return a scope to its caller. It returns a single
result: the node's LQP. Its output type is the node's type: an `NqlType`,
whose element is a `StructType` for a struct literal or projection and a
scalar type otherwise.

Anything in the caller that needs to know "what does this node make
available" reads that result. In particular, a projection derives its
input frame purely from the result of visiting its input: the fields of
the input LQP's type.

This is the key asymmetry: **scope flows down (as a stack), the result
flows up.** Each frame in the scope is paired with its context, the `K`
of what is built under it; the last frame pushed has the current `K`.
Sibling fields of a struct do not see each other's entries via "child scope
plumbing" — they see them because the enclosing struct mutates a shared
frame in the scope it passes to each sibling.

## Invariants

These apply to building the LQP.

- Within a struct, a field sees only the fields lexically before
  it. `{a: 1, b: a + 1}` is fine; `{b: a + 1, a: 1}` is a compile-time
  error — `a` is not yet declared when `b` is checked. Mechanically,
  this falls out of the frame discipline: a frame contains only entries
  already built, so a forward-referenced sibling is simply not in the
  frame yet.
- Resolution walks innermost to outermost. The policy is isolated;
  changing it does not touch scope construction.
- A name denotes the whole value it resolves to. **A name is paired with
  the rows of the context of the frame it resolves in**, and with nothing
  deeper: over the rest of the enclosing context `K` (the rows the
  expression is evaluated for: the rows of the nearest projection, value
  projection, filter or `group` argument that encloses it in the query,
  `()` when none does)
  it is broadcast, the same value in every row. The context of a frame is
  the `K` of an expression placed directly in it, which the scope
  records with it: `()` for the catalog, the rows of the dot's body,
  projection, value projection, filter or `group` argument that pushed it,
  and for a struct literal's or pipe's frames the `K` they were pushed in. So a field of an outer current element
  is that element's field (in `students.{name, x: results.{n: name}}`,
  `n` is the current student's name), while a table named inside a
  projection over itself is the whole table (`courses.{n: count(courses)}`
  is 3 per course). Inside `K`, every expression's cardinality starts
  with `K`.
- Within a struct, the active frame is mutated in place as
  siblings complete. Later siblings see the mutations because the scope
  list passed to each child holds a reference to the same frame.
- A struct `{…}` is applied to an input. A projection `x.{…}`
  applies it to each element of `x`; a function argument (`group`'s
  `by:` and `into:`) is applied to what the function chooses. Applied to
  an input, a struct extends scope with three frames: an *input frame*
  (derived from the result of visiting the input expression), a
  bound-name frame (below) and a growing *output frame*. A struct
  literal is applied to nothing: once per row of `K`, it extends scope
  with its output frame only, so `it` and every other name in it resolve
  as around it, and it takes no binder. All frames are visible inside field expressions via walk-frame. A shorthand
  field `a.{x}` is short for `a.{x: x}`, so its name resolves by the
  same walk as any other name. Only `*` is structural — it expands every
  field `f` of the innermost bound value (below) as `f: it.f`, in a struct
  literal too: `courses.{x: {*}}` gives each course's fields to `x`, and
  `results | {*}` gives a struct with one list per field of `results`. The
  input need not be a struct: a non-struct input frame contributes no
  names, and `*` over a value that is not a struct, or with nothing bound,
  is an annotation error.
- A filter extends scope only for its predicate. It requires an input
  longer than the enclosing context `K` (a list in each row) and a
  predicate that is one bool per element, and pushes an input frame derived from
  that input, like a projection without an output frame. Filters do not
  contribute entries visible to later expressions.
- A value projection `x.(e)` evaluates `e` per element of `x`. `e` sees
  what a field of `x.{…}` sees — an input frame derived from `x`, then the outer
  frames — but there is no output frame, since there are no siblings.
  The result is `e`'s value per element of `x`, like a projection field
  (the value itself when `x` is not a list): a row-independent value is
  repeated per row and a nested list stays nested, so `courses.(lectures)`
  is a list of lists.
- A bound-name frame binds a **bound name** to its bound value. A
  projection, a value projection, a filter and a `group` argument push
  one above their input frame, and a dot and a pipe push one alone. The bound
  value is: inside a projection's struct (a `group` `by:` struct included) or a
  value projection, the current element of the input (the whole input
  when it is not a list); inside a filter predicate, the element being
  tested; inside a pipe's body as below; inside a `group` `into:` struct,
  the group's elements (below). It is bound whether or not the
  element is a struct (`(students.cohort)[it >= 2024]`), and a struct
  literal inside reads it too (`students | {n: count(it)}`). The bound name
  is `it`, or `c` when a **binder** `c =>` is written at the start of a
  projection's or function argument's struct, a value projection's body,
  a filter predicate or a pipe's body (`courses.{c => …}`,
  `group(x, by: {…}, into: {g => …})`, `courses.(c => …)`,
  `results[r => …]`, `x | xs => …`).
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
    projection, function argument, value projection, filter predicate or
    pipe body is an annotation error.
  - Without a binder, an outer element is reached through a sibling:
    `courses.{c: it, x: lectures.{t: c.title}}`.
- A pipe `x | e` visits `x` in the current scope, then evaluates `e` once
  with one extra frame that binds only its bound name (`it`, or `xs` in
  `x | xs => e`), to `x` as a whole: all its list levels, not an element.
  A pipe binder's body ends at the next `|`. The frame contributes no names and no
  rows, so names in `e` resolve and aggregates fold exactly as they would
  without the pipe: `courses.{n: lectures | count(it)}` is
  `courses.{n: count(lectures)}`. The pipe's result is `e`'s; `x`'s LQP
  is in the plan only when `e` reads the bound name.
- `group(x, by: {…})` derives a new struct-typed table from `x`. Its `by:`
  struct is scoped exactly like the struct of `x.{…}`: an input frame for the
  grouped element plus a growing output frame. The result's fields are the key
  fields plus `value`, so later projections see only those names; non-key
  input fields are available only under `value`.
- `group(x, by: {…}, into: {…})` replaces `value` with the fields of
  `into:`. The `into:` struct is scoped like the struct of a projection over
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
- An aggregate (`count(x)`, `single(x)`, `sum(x)`, `min(x)`, `max(x)`, `avg(x)`,
  `any(x)`, `all(x)`) does
  **not** push any scope frame. Its operand is visited in the current
  scope. For example, `count(lectures)` can resolve `lectures` inside
  `courses.{lecture_count: count(lectures)}` because the surrounding
  projection has already pushed the `courses` input frame; top-level
  `count(lectures)` is still out of scope. The aggregate's result is one
  value per row of the enclosing context `K` (a list for `single` of a list), the rows of the nearest projection, value
  projection, filter predicate, `by:` or `into:` struct that encloses it
  in the query (`()` when none does): the aggregate folds the first axis of its operand
  past `K`, and there must be at least one.
- Literals, list literals, arithmetic, unary, aggregate, `flatten` and
  field reference expressions pass scope to their children unchanged, so a
  list literal's elements, unlike a struct's fields, do not see each other.
- A **step** is what follows an expression: a field access `.name`, a
  struct projection `.{…}`, a value projection `.(…)` or a bracket `[p]`.
- `.` associates to the right: `x.s.t` is `x.(s.t)`. A dot `x.body`
  builds `body` once per immediate element of `x`, in a bound-name frame
  that binds the element to `it` and gives no other names: the step the
  body starts with is applied to `it` (`.f` is `it.f`), and the body sees
  no field of the element by name. So a step sees only the names of the
  element it is applied to: names visible *across* a step are bounded by
  its result — there is no automatic walk-through to grandparent frames.
  Written as `x.(s.t)`, the body `(s.t)` sees the names of `x`'s element,
  which the value projection's input frame gives.
- A step is applied to each **immediate element**
  ([cardinality.md](cardinality.md)) of what it follows: each element on
  the first axis past the context `K`, which in a dot's body has one row
  per immediate element of the dot's source; when the value has no axis
  past `K`, the step is applied to it once per row. On a list of lists the elements are lists: `(courses.lectures)` is
  a parenthesized expression, which behaves like a name holding its
  value, each course's list of lectures, so
  `(courses.lectures).(count(it))` counts each course's lectures. A bare
  field name `f` of the element in a step means `it.f`, so on a list of
  structs it is a list: `(courses.lectures).{week}` is
  `(courses.lectures).{week: it.week}` and gives each course its weeks.
  After a step that adds several axes, the next step goes one axis
  deeper: in `courses.lectures.{week}` it is applied to each lecture.
- A bracket associates to the right like any other step: it filters
  what is immediately on its left, which must be a list: what the step on
  its left gives for each element (`courses.lectures[week > 1]` filters
  each course's lectures), or a whole expression (`courses[…]`,
  `(students.cohort)[…]`). After a step that gives one value per element there is
  nothing to filter: `students.cohort[it > 2023]` is
  `students.(cohort[it > 2023])`, an error. To filter such values, put
  the list they come from and the steps after it in parentheses:
  `(students.cohort)[it > 2023]` keeps the cohorts after 2023, and
  `courses.(lectures.week)[it > 1]` each course's weeks after week 1.

## Build and execution

- **Build** — `visit` returns the node's LQP, which carries its type; it
  may push frames onto scope when descending into a struct or another
  scoped construct. Failure modes (an annotation error): name not in
  scope, type error.
- **Execution** walks the LQP and has no scope: every name is already an
  edge to the node it resolved to, so a name that was built cannot be
  missing at run time. Failure modes: run-time errors (division by zero,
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
annotation error: `x` is not in scope inside the last step. In
`{x:1}.({a: x+1}.{b: x})`, `x` is in scope.
