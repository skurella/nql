# Outer names denote whole values: design

How the annotator, LQP builder and executor implement two rules the
language-evolution doc agrees on (`docs/2026-11-10 language
evolution.md`): "Outer names denote whole values" and "Pointwise
operations between two lists". It lands as two PRs:

1. **Operators between two lists are a type error.**
2. **Outer names denote whole values.**

Results marked "main" were run on `main`. Results under this design
were run on the implementation; all walk-throughs match.

## The rules

From the language-evolution doc, "Outer names denote whole values
(Agreed)":

> A name that is not a field of the current element or of an element
> the path passed through is the whole value it names, the same for
> every row. Nothing is aligned implicitly. In particular, a table
> mentioned inside a projection over itself is the whole table

"The current element" here includes the current elements of
*enclosing* projections, not only the innermost one: in
`students.{x: results.{n: name}}`, `name` is the current student's
name. The clause "an element the path passed through" is the chain
rule, which is a separate change (PR #35).

From "Pointwise operations between two lists (Agreed)":

> Arithmetic between two lists is a type error. Write
> `items.(count * price)`, not `items.count * items.price`.

## Terms

From `docs/cardinality.md`, `docs/scope.md` and `docs/lqp.md`:

- **Alignment**: an identity for one list's rows. The test catalog
  (`python/tests/catalog.py`) creates one per table and one per nested
  list field. Below, `C` is the alignment of `courses`, `L` of a
  course's `lectures`, `S` of `students`, `R` of `results`, `D` of
  `degrees`, `Y` of a degree's `years`.
- **Cardinality**: a stack of alignments. `courses.lectures.week` is
  `int @ (C, L)`. Each position in the stack is a **level**.
- **Enclosing context `K`**: the rows an expression is evaluated for:
  the cardinality of the innermost projection, value projection, filter
  predicate or `by:` body whose input has rows, and `()` at top level
  (`context_cardinality` in `nql/planner/scope.py`).
- **Lift**: a `LiftNode` brings its producer to a longer cardinality,
  over a donor. Its `zip_depth` says how: the producer is zipped with
  the donor over the first `zip_depth` levels and broadcast over the
  donor's remaining levels. Below, a value is **paired** with rows when
  it is zipped with them.
- A name **resolves in** a frame of the scope: the schema frame (a
  table), an input frame (a field of a current element), or the frame
  of a struct literal or a projection's output (a struct item; both are
  `BodyFrame` in `nql/planner/scope.py`).

Defined here:

- The **context of a frame**: the enclosing context `K` of an
  expression placed directly in that frame. For the schema frame it is
  `()`. For an input frame it is that frame's input cardinality. For a
  `BodyFrame` or a pipe's frame it is the context of the nearest input
  frame beneath it, or `()`. (Under principle 1 a single struct inside
  a row is itself lifted to `K`, so the clause "whose input has rows"
  in the definition of `K` no longer excludes anything.)

## Principles

1. **Inside a context `K`, every expression's cardinality starts with
   `K`.** An expression is evaluated once per row of `K`; whatever
   follows `K` in its cardinality is a list in each row.
2. **A name is paired with the rows of the context of the frame it
   resolves in, and with nothing deeper.** That context is a leading
   part of the current `K`. Over the rest of `K`, the name's value is
   broadcast: it is the whole value in every row.
3. **Pairing is never decided by comparing alignments.** It is decided
   by position: the first `len(K)` levels of an expression are the rows
   of `K`. An alignment may therefore repeat in a cardinality, in the
   annotator and in the LQP: in `courses.{nested: courses}`, `nested`
   is `(C, C)`. No alignment is minted for a reference.
4. **A projection preserves its input's cardinality.** Filter and
   `group` still mint a fresh alignment for their result's rows,
   because the row set changes.

## Mechanism

### Name references

A name resolves in a frame whose context has length `d`. The value
stored there has a cardinality `c` that starts with that context
(principle 1). At a reference in context `K`:

- the reference's cardinality is `K` followed by `c[d:]`;
- if `d < len(K)`, the builder emits a `LiftNode` with `zip_depth = d`
  and the innermost input frame's LQP as donor. If `d = len(K)`, no
  lift is needed.

| the name resolves in | `d` |
|---|---|
| the schema frame | 0 |
| an outer input frame | the length of that frame's input cardinality |
| an outer `BodyFrame` (an item bound further out) | the length of `K` where the item was bound |
| the innermost input frame, a sibling item, `it` | `len(K)`: no lift |

### Everything else, by length

- **Literal:** lifted to `K` with `zip_depth 0`, over the innermost
  input frame's LQP as donor, like a name.
- **Struct literal:** its cardinality is `K`, wherever it appears. On
  main it is `()` when the literal is an input, a field-access object
  or an operand; that special case (`parent_cardinality`) goes away.
- **Unary operator, `*`, pipe:** nothing to decide. A unary operator
  keeps its operand's cardinality. `*` expands to fields of the
  innermost input frame, which are at `K`. A pipe's `it` is its
  left-hand value, already at `K`.
- **Results:** a projection's result has its input's cardinality, and a
  value projection's result is its body's. A filter's result is its
  input's with a fresh alignment for the last level, and `group`'s is
  its input's with a fresh alignment for the last level, plus a fresh
  alignment for `value`; both as on main.
- **Field access:** the struct's cardinality followed by the field's
  own (relative) cardinality. Plain concatenation: no shared leading
  part is absorbed.
- **Input of a projection, value projection, filter or `group`:**
  visited in the enclosing scope, so it starts with `K`. Its whole
  cardinality becomes the context of its input frame. Filter and
  `group` need an input longer than `K`.
- **Struct item:** stored relative to its row, by dropping the first
  `len(K)` levels.
- **Aggregate:** its result is at `K`. It folds every level of its
  operand past `len(K)`, and is an error when there is none.
- **Operator:** at least one operand must be at exactly `K`, i.e. one
  value per row. It is lifted to the other operand with
  `zip_depth = len(K)`. Two operands that are both lists in each row
  are a type error.
- **Filter predicate:** must be at exactly the filter input's
  cardinality: one bool per element.

After this, the annotator decides nothing by comparing two alignments.
`lift_cardinality` (longest common prefix), `aggregate_cardinality`
and `common_cardinality` are removed, `effective_type` (plain
concatenation) is new, and a
binary operator's result is the longer operand's cardinality, so no
code site can keep pairing by alignment by accident. That includes
`InputFrame.lookup` and `nql/tooling/schema_display.py`, which used
`lift_cardinality` on main.
Alignment identity is then consulted only by assertions (the LQP
nodes' own contract checks, `lower_cardinality`) and by display. This drops requirement 2 of
`docs/cardinality.md` ("a type must say whether two many-shaped values
correspond row by row"): the scope says it, not the type.

### LQP builder and executor

The annotator records `d` for every reference it lifts. The builder
reads it as the `LiftNode`'s `zip_depth`, where today it takes the
longest common prefix of producer and target. Because every expression
is already at `K`, the lifts the builder inserts today where a value is
consumed (a struct item, a projection input, a value projection body)
go away; only the operand lift remains there. The executor is unchanged
(#59): it zips `zip_depth` levels and broadcasts the rest.

## Walk-throughs

Data: `courses` has three courses ("Signals and Systems", "Information
Theory", "VLSI Design"), each with three lectures, weeks 1 to 3.
`students` are Ada (2024), Grace (2023) and Katherine (2024). `results`
has four rows: two for Ada, one each for Grace and Katherine. `degrees`
has three degrees with 2, 2 and 0 years.

### 1. The current element and the whole table

```
courses.{current: it, nested: courses}
```

| expression | resolves in | `d` | cardinality at `K = (C)` |
|---|---|---|---|
| `it` | the projection's input frame | 1 | `(C)`, no lift |
| `courses` | the schema frame | 0 | `(C)` followed by `(C)`: `(C, C)`, `zip_depth 0` |

The result is `{current, nested} @ (C)`: `result.current` is `(C)` and
`result.nested` is `(C, C)`, three courses each holding all three.

```
students.{current: it, nested: students}.{d: nested.cohort - current.cohort}
```

- In the second projection `K = (S)`. `nested.cohort` is `(S, S)` and
  `current.cohort` is `(S)`.
- `current.cohort` is at exactly `K`, so it is lifted to the other
  operand with `zip_depth 1`.
- Result: `[0, -1, 0]`, `[1, 0, 1]`, `[0, -1, 0]`.

### 2. A field of an outer current element

```
students.{name, x: results.{n: name}}
```

| expression | resolves in | `d` | cardinality |
|---|---|---|---|
| `results` | the schema frame | 0 | at `K = (S)`: `(S, R)`, `zip_depth 0` |
| `name` in `n: name` | the outer output frame (the item `name`), context `(S)` | 1 | at `K = (S, R)`: `(S, R)`, `zip_depth 1` |

Each student's `x` has four entries (all of `results`), each with `n`
the current student's name. main gives `["Ada", "Grace", "Katherine"]`
in every `n`.

### 3. A correlated filter

```
students.{name, n: count(results[student_name = name])}
```

- `results` is `(S, R)`; the filter's input frame has context `(S, R)`.
- `student_name` is a field of the filter's current element: `(S, R)`.
- `name` resolves in the outer output frame (`d = 1`): `(S, R)`,
  `zip_depth 1`.
- Both operands are at exactly `K = (S, R)`. The predicate is one bool
  per element.
- The filter mints a fresh alignment for its result's rows, and
  `count` folds everything past `len(K) = 1`.
- Result: 2, 1, 1. main: a type error.

### 4. A nested list of the enclosing element

```
courses.{x: lectures.{n: count(lectures)}}
```

| expression | resolves in | `d` | cardinality |
|---|---|---|---|
| `lectures` (the inner input) | the `courses` input frame, innermost at that point | 1 | `(C, L)` at `K = (C)`, no lift |
| `lectures` in `count(…)` | the `courses` input frame, now an outer one (a lecture has no `lectures` field) | 1 | at `K = (C, L)`: `(C, L)` followed by `(L)`: `(C, L, L)`, `zip_depth 1` |

`count` folds everything past `len(K) = 2`: 3 for every lecture. main
gives an error: the operand has nothing to fold beneath the enclosing
context.

LQP sketch (projection nodes omitted):

```
%0 = scan 'courses'                 @ (C)
%1 = field_access %0 "lectures"     @ (C, L)     the inner projection's input
%2 = lift %1 to %1 zip_depth 1      @ (C, L, L)  the course's lectures, per lecture
%3 = aggregate count %2             @ (C, L)
```

### 5. The same name at any depth

| query | cardinality of the aggregate's operand | result | main |
|---|---|---|---|
| `count(courses)` | `(C)` at `K = ()` | 3 | 3 |
| `courses.{n: count(courses)}` | `(C, C)` | 3 per course | error |
| `courses.{x: students.{n: count(courses)}}` | `(C, S, C)` | 3 per course per student | 3 |
| `courses.{n: count(courses.lectures)}` | `(C, C, L)` | 9 per course | 3 |
| `students.{share: cohort / sum(students.cohort)}` | `(S, S)`, `sum` at `(S)` | each cohort divided by 6071 (0: integer division) | error |

The last two rows are the language-evolution doc's own examples.

### 6. An element stored in its own child rows

```
courses.{c: it, x: lectures.{y: c}}.x.y.lectures.week
```

- `c` in `y: c` resolves in the outer body frame (`d = 1`): at
  `K = (C, L)` it is `(C, L)`, `zip_depth 1`.
- `y`'s `lectures` field keeps its own cardinality `(L)`, so
  `.x.y.lectures.week` is `(C, L, L)`: per course, per lecture, its
  course's weeks `[1, 2, 3]`.
- main crashes with `AssertionError`.

### 7. A filter over the table inside its own projection

```
courses.{x: courses[title = "VLSI Design"]}
```

- `courses` is `(C, C)`. The filter's input is longer than `K = (C)`,
  so it filters the inner level.
- Result: in every row, a one-element list holding the VLSI Design
  course. main: the same.

### 8. A chain

```
courses.lectures.{week, c: courses.title}
```

- The projection's input frame has context `(C, L)`.
- `courses.title` resolves in the schema frame: `(C, L, C)`.
- Every lecture gets `["Signals and Systems", "Information Theory",
  "VLSI Design"]`. main gives each lecture its own course's title.

The lecture's own course title, read in the course's projection:

```
courses.{t: title, x: lectures.{week, c: t}}
```

`t` resolves in the outer body frame (`d = 1`), so it is paired with
the course: `(C, L)`.

### 9. A projection's result pairs with nothing implicitly

```
students.{c: cohort}.c + students.cohort
```

Both operands are lists at `K = ()`: a type error. Write
`students.(cohort + cohort)`. main gives `[4048, 4046, 4048]`.

### 10. Why operators between two lists must be an error

```
degrees.{d: it, x: degrees.{a: d.years.year + years.year}}
```

- The inner `K` is `(D, D)`.
- `d.years.year` is `(D, D, Y)`: the years of the outer degree.
- `years.year` is `(D, D, Y)`: the years of the inner degree.
- The cardinalities are equal, but the lists belong to different
  degrees, with 2 and 0 years. An alignment of a nested list names one
  row set per parent row, and the cardinality doesn't say which
  parent. Pairing them by equal alignments is unsound.
- With the operator rule, neither operand is at exactly `K`, so this is
  a type error.

### 11. Frames that add no rows

```
courses.{n: lectures | count(it)}
courses.{x: term.(name)}
```

- A pipe binds `it` to its left-hand value as a whole. Its frame has
  the context it was pushed in, so `it` needs no lift: 3 per course.
- `term` is a single struct, lifted to `(C)`. The value projection's
  input frame has context `(C)`, the same as outside it, and `name` is
  `term`'s field: `"Spring 2026"` per course.

## Changes in meaning from main

From the operator rule (first PR):

- An operator between two lists is a type error:
  `courses.{q: lectures.week + lectures.week}` becomes
  `courses.{q: lectures.(week + week)}`, and
  `students.cohort + students.cohort` becomes
  `students.(cohort + cohort)`.

From outer names (second PR):

- A table named inside a projection over itself is the whole table
  (walk-throughs 5, 7 and 8).
- A field of an outer current element is that element's field at any
  depth (walk-throughs 2 and 3).
- A nested list of an enclosing element, read inside a projection over
  that same list, is the whole list (walk-through 4).
- An item bound further out is the whole value in every inner row:
  in `courses.{p: lectures.week, q: lectures.(week + p)}`, `p` is the
  whole list per lecture, so `q` is `[[2, 3, 4], [3, 4, 5], [4, 5, 6]]`.
  main gives `[2, 4, 6]`.
- A filter predicate that names its own table is no longer one bool per
  element: `students.cohort[students.cohort >= 2024]` becomes
  `students.cohort[it >= 2024]`.
- A correlated filter over the same table compares against the current
  element: `students.{n: name, m: students[name = n]}` gives the
  matching student. main gives every student.
- A projection over a single struct inside a row is evaluated per row:
  in `courses.{x: term.{n: name, t: title}}`, `t` is the current
  course's title. main gives all three titles in every course.
- Filtering or grouping a value that is single per row is an error:
  `courses.{x: title[title = "VLSI Design"]}`,
  `courses.{x: lectures.{y: it[week > 1]}}`,
  `courses.{x: lectures.{g: group(it)}}`. These run on main.
- More comparisons between a row's value and an outer value type-check:
  `courses.{x: lectures.{y: staff_name = students.name}}`.
- Queries that crashed on a repeated alignment now run
  (walk-through 6).

Each PR counts its changes with the before/after comparison over
`python/tests/queries.py` and a 16,080-query corpus generated for
these PRs (not in the repo: the annotator tests' error lists plus
generated queries over the test catalog).

## Display

Two things change in the LQP text, the plan graph and hover types. The
owner confirms both in the second PR.

- A cardinality can repeat an alignment, e.g. `@ (A, A)`.
- Every literal and outer name in a row is shown at `K`, with its own
  lift. In `results.{adjusted: grade + 5}`, `5` is `int @ (A,)`, lifted
  over the scan; on main it is `int`, lifted over the other operand.
