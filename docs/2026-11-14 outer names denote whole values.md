# Outer names denote whole values: proposal

This is a proposal, not yet implemented. It describes how the annotator,
LQP builder and executor should implement the rule "Outer names denote
whole values", which the language-evolution doc agrees on
(`docs/2026-11-10 language evolution.md`). It builds on PR #58, under
which every expression is lifted to its enclosing context.

The "main" and "#58" results below were run; the results under this
proposal are reasoned from the mechanism.

## The rule

From the language-evolution doc, "Outer names denote whole values
(Agreed)":

> A name that is not a field of the current element or of an element
> the path passed through is the whole value it names, the same for
> every row. Nothing is aligned implicitly. In particular, a table
> mentioned inside a projection over itself is the whole table

and "`it` — the innermost input (Agreed)": inside `x.e`, `it` is "the
current element of `x`".

How this proposal reads "the current element": it includes the current
elements of *enclosing* projections, not only the innermost one. That
is the owner's request behind #58: in `students.{x: results.{n: name}}`, `name`
is the current student's name (walk-through 2). The clause "an element
the path passed through" is PR #35's chain rule; this proposal leaves
it to #35.

```
courses.{current: it, nested: courses}
```

In each row, `current` is that course, and `nested` is the whole
`courses` table.

## Terms

From `docs/cardinality.md`:

- **Alignment**: an identity for one list's rows. The test catalog
  (`python/tests/catalog.py`) creates one per table and one per nested
  list field. Below, `C` is
  the alignment of `courses`, `L` of a course's `lectures`, `S` of
  `students`, `R` of `results`.
- **Cardinality**: a stack of alignments. `courses.lectures.week` is
  `int @ (C, L)`.
- **Lift**: a `LiftNode` brings a value to a longer cardinality. It is
  *pointwise* on the alignments the value shares with the target
  (element *i* with element *i*). Along the other alignments it repeats
  the value whole.
- **Enclosing context `K`**: "the rows the aggregate is evaluated
  for". `docs/scope.md` (the aggregate bullet) says which: the
  cardinality of the innermost projection, value projection, filter
  predicate or `by:` body whose input has rows, and `()` at top level.
  Since #58, every expression is lifted to `K`, not only aggregates.
- **Minting a fresh alignment**: creating an alignment that nothing
  else carries. A filter already does this for its result's rows:
  `(A,)` becomes `(A',)`. Below, a fresh alignment is written as the
  letter it replaces plus a digit (`C1`, `L2`); the digits only tell
  fresh alignments apart.

Defined here:

- **Iterated alignments** of a projection, value projection, filter or
  `group`: the alignments its input has beyond `K`, after the input is
  lifted to `K`. The body runs once per element along them. A pipe and
  a struct literal iterate nothing.
- **Resolving frame** of a name reference: the scope frame the name
  resolves in (`docs/scope.md`). For a table it is the schema frame at
  the bottom of the scope stack. For a struct item it is the output
  frame holding the item. For a field of a current element it is that
  input frame.
- A reference **crosses** an input frame when that frame was pushed
  after the reference's resolving frame, i.e. lies between the
  resolving frame and the reference. A projection's input frame
  and its output frame belong to the same projection, so a sibling item
  never crosses its own projection's input frame.

## Principles

1. **A projection preserves `K`** (`docs/cardinality.md`, "Projection
   Relativizes Bindings"). The rows of `courses.{…}` keep `C`, so a
   projection's result still pairs pointwise with its input.
2. **The current element keeps the iterated alignments.** `it` and the
   fields of the current element carry them. That is what makes them
   pointwise with the rows.
3. **A name read from outside a frame never carries that frame's
   iterated alignments.** It is the whole value, so it must not be
   pointwise with those rows. It gets fresh alignments in their place.
4. **An alignment appears at most once in a cardinality**, including
   the alignments of nested fields once a field is accessed. Otherwise
   a lift can't tell which position a value pairs with.

## Mechanism

1. **Each input frame mints its fresh alignments once.** When a
   projection, value projection, filter or `group` pushes its input
   frame, it mints one fresh alignment for each of its iterated
   alignments: `C1` for `C`, `L2` for `L`, and so on. These are stored
   with the frame.
2. **A reference replaces the alignments of every frame it crosses.**
   When a name resolves, the annotator collects the frames the
   reference crosses. Each crossed frame's iterated alignments are
   replaced by that frame's fresh ones, everywhere in the name's type:
   in its cardinality and in the cardinalities of its nested fields.
   Every reference crossing the same frame gets the same fresh
   alignments, so two references to `students` in one body still pair
   with each other (walk-through 6).
3. **The result is lifted to `K`**, as on #58.
4. **LQP builder:** where the annotator replaced alignments, the builder
   wraps the reference's LQP in a new node, `FreshAlignmentNode` (name
   open), whose output type is the replaced type. Then comes the usual
   `LiftNode` to `K`.
5. **Executor:** `FreshAlignmentNode` returns its input's value
   unchanged. The executor's lift already compares the producer's and
   donor's alignments by identity: matching ones are zipped, the rest
   broadcast. Because the producer now carries `C1` rather than `C`,
   the lift broadcasts instead of zipping.

Why a new node rather than a `LiftNode` with a different output type:
the executor's lift reads the *producer's* cardinality, not the lift's
own output type. A scan of `courses` (`C`) lifted to `K = (C)` would
still be zipped. The fresh alignments have to be on the producer.

**Guarantee.** A value bound at frame `F` has a cardinality that starts
with the enclosing context at `F`, which is a prefix of the reference's `K`. Its remaining
alignments are disjoint from `K`: the only alignments `K` adds after
`F` are the iterated alignments of crossed frames, and those were
replaced. So the lift of a name to `K` is always a prefix match. A name
reference can't produce "alignment combination is not supported" any
more.

## Walk-throughs

Data: `courses` has three courses ("Signals and Systems", "Information
Theory", "VLSI Design"), each with three lectures, weeks 1 to 3.
`students` are Ada (2024), Grace (2023) and Katherine (2024). `results`
has four rows: two for Ada, one each for Grace and Katherine.

### 1. The current element and the whole table

```
courses.{current: it, nested: courses}
```

| step | expression | resolving frame | crosses | type |
|---|---|---|---|---|
| outer input | `courses` | schema frame | nothing (top level) | `(C)`; the projection iterates `C` and mints `C1` |
| item | `it` | the projection's input | nothing | `(C)` |
| item | `courses` | schema frame | the projection's input frame: `C` → `C1` | `(C1)`, lifted to `K = (C)`: `(C, C1)` |

The result is `{current, nested} @ (C)`. `result.current` is `(C)`, and
`result.nested` is `(C, C1)`: three courses, each holding all three.

Using both in a projection over the result:

```
courses.{current: it, nested: courses}.{same: nested.title = current.title}
```

- `nested.title` is `(C, C1)` and `current.title` is `(C)`.
- `current.title` is lifted to `(C, C1)`: pointwise on `C`, repeated
  along `C1`.
- Result: `[true, false, false]`, `[false, true, false]`,
  `[false, false, true]`.

Had `nested` been `(C, C)`, the lift couldn't tell which `C`
`current.title` pairs with (principle 4).

### 2. A field of an outer current element: the original bug

```
students.{name, x: results.{n: name}}
```

| step | expression | resolving frame | crosses | type |
|---|---|---|---|---|
| outer input | `students` | schema frame | nothing | `(S)`; iterates `S`, mints `S1` |
| inner input | `results` | schema frame | outer frame (`S` → `S1`; `results` has no `S`) | `(R)`, lifted to `K = (S)`: `(S, R)`; iterates `R`, mints `R2` |
| inner item | `name` | outer input frame | inner frame (`R` → `R2`; `name` has no `R`) | `(S)`, lifted to `K = (S, R)`: pointwise on `S` |

Each student's `x` has four entries (all of `results`), each with `n`
the current student's name: `"Ada"` four times in Ada's row. Same as
#58; main gave `["Ada", "Grace", "Katherine"]` in every `n`.

### 3. A correlated filter

```
students.{name, n: count(results[student_name = name])}
```

- `results` crosses the outer frame and has no `S`, so it stays `(R)`,
  lifted to `(S, R)`. The filter iterates `R`.
- In the predicate, `student_name` is a field of the filter's current
  element, `(S, R)`.
- `name` is bound in the outer input frame. It crosses the filter's
  frame, but has no `R`, so it stays `(S)`, lifted to `(S, R)`:
  pointwise, the current student.
- The filter's result gets a fresh alignment for its rows, as today:
  `(S, R3)`. `count` folds `R3`.
- Result: 2, 1, 1.

main: type error. #58: same as here.

### 4. A nested list of the enclosing element

```
courses.{x: lectures.{n: count(lectures)}}
```

| step | expression | resolving frame | crosses | type |
|---|---|---|---|---|
| outer input | `courses` | schema frame | nothing | `(C)`; iterates `C` |
| inner input | `lectures` | outer input frame | nothing | `(C, L)`; `K = (C)`, iterates `L`, mints `L2` |
| inner item | `lectures` | outer input frame (a lecture has no `lectures` field) | inner frame: `L` → `L2` | `(C, L2)`, lifted to `K = (C, L)`: `(C, L, L2)` |
| | `count(…)` | | | folds `L2`, the alignment not in `K`: `int @ (C, L)` |

Result: 3 for every lecture. On main and #58 this is an error ("aggregate
'count' operand has no axis to fold beneath the enclosing context"),
because the inner `lectures` was the current lecture.

LQP sketch (projection nodes omitted):

```
%0 = scan 'courses'                        @ (C)
%1 = field_access %0 "lectures"            @ (C, L)     inner projection's input
%2 = fresh_alignment %1 {L → L2}           @ (C, L2)    inner `lectures`
%3 = lift %2 to %1                         @ (C, L, L2) zip on C, broadcast along L
%4 = aggregate count %3                    @ (C, L)
```

At execution, `%2` is `%1`'s value. `%3`'s lift sees `C` = `C` and zips
courses. It then sees `L2` ≠ `L` and repeats each course's lecture list
once per lecture.

### 5. The same name at any depth

| query | crosses | `courses` lifted to `K` | result | main | #58 |
|---|---|---|---|---|---|
| `count(courses)` | nothing | `(C)` at `K = ()` | 3 | 3 | 3 |
| `courses.{n: count(courses)}` | `C` → `C1` | `(C, C1)` | 3 per course | error | error |
| `courses.{x: students.{n: count(courses)}}` | `S` → `S2` (no effect), `C` → `C1` | `(C, S, C1)` | 3 per course per student | 3 | error |
| `courses.{n: count(courses.lectures)}` | `C` → `C1` | `courses.lectures` is `(C1, L)`, lifted to `(C, C1, L)` | 9 per course (all lectures of all courses) | 3 | 3 |
| `students.{share: cohort / sum(students.cohort)}` | `S` → `S1` | `(S, S1)`; `sum` folds `S1` | each cohort divided by 6071, the sum of all cohorts | error | error |

The last two rows are the language-evolution doc's own examples.

### 6. Two references in one body pair with each other

```
students.{d: students.cohort - students.cohort}
```

- Both references cross the same frame, so both get the same `S1`:
  `(S, S1)` and `(S, S1)`.
- They pair pointwise: `[0, 0, 0]` per student.

If each reference minted its own, this would subtract two unrelated
lists and be an error, while the same expression at top level works.
(The language-evolution doc separately makes arithmetic between two
lists a type error, which would reject both. The point here is
only that two references in one body agree with each other.)

The current student against the whole column:

```
students.{x: cohort + students.cohort}
```

- `cohort` is a field of the current element: `(S)`.
- `students.cohort` is `(S, S1)`.
- Result: `[4048, 4047, 4048]`, `[4047, 4046, 4047]`,
  `[4048, 4047, 4048]`.
- main and #58: `4048, 4046, 4048`, reading `students.cohort` as the
  current student.

### 7. An element stored in its own child rows

```
courses.{c: it, x: lectures.{y: c}}.x.y.lectures.week
```

| step | expression | resolving frame | crosses | type |
|---|---|---|---|---|
| outer input | `courses` | schema frame | nothing | `(C)` |
| item `c` | `it` | outer input frame | nothing | `(C)`; its `lectures` field is `(L)` relative |
| inner input | `lectures` | outer input frame | nothing | `(C, L)`; iterates `L`, mints `L2` |
| inner item | `c` | outer output frame | inner frame: `L` → `L2`, inside `c`'s `lectures` field | `(C)` with `lectures` `(L2)` relative, lifted to `(C, L)` |

- `.x.y.lectures.week` is `(C, L, L2)`.
- Per course, per lecture: its course's weeks, `[1, 2, 3]`.
- Without replacing inside the nested field it would be `(C, L, L)`.
  main crashes with `AssertionError`, and #58 rejects it with
  "alignment combination is not supported".

### 8. A filter over the table inside its own projection

```
courses.{x: courses[title = "VLSI Design"]}
```

- `courses` crosses the outer frame: `(C1)`, lifted to `(C, C1)`.
- The filter iterates `C1`. `title` is a field of its current element.
- Result: in every row, a one-element list holding the VLSI Design
  course.
- main: the same. #58: an error (it read `courses` as the current
  course).

### 9. A chain

```
courses.lectures.{week, c: courses.title}
```

- The projection's input is `(C, L)` at `K = ()`, so it iterates `C`
  and `L` and mints `C1` and `L2`.
- `courses.title` crosses it: `(C1)`, lifted to `(C, L, C1)`.
- Every lecture gets `["Signals and Systems", "Information Theory",
  "VLSI Design"]`.
- main and #58 give each lecture its own course's title.

The lecture's own course title, written so it is read in the course's
projection:

```
courses.{t: title, x: lectures.{week, c: t}}
```

- `t` is bound in the outer output frame and crosses the inner frame,
  which iterates `L`.
- `t` has no `L`, so it stays `(C)`, lifted to `(C, L)`: pointwise, the
  lecture's course.

With PR #35, `courses.lectures.{week, staff_name}` reads the lecture's
course's field directly. The course's frame belongs to the chain's own
projection, so the reference crosses nothing.

### 10. A projection's result pairs with its input

```
students.{c: cohort}.c + students.cohort
```

- The projection preserves `S` (principle 1), so `.c` is `(S)`.
- `students.cohort` at top level crosses nothing: `(S)`.
- They are pointwise: `[4048, 4046, 4048]`, unchanged.

The language-evolution doc separately makes arithmetic between two
lists a type error, which would reject this query. That rule is
independent of this proposal.

### 11. Frames that iterate nothing

```
courses.{n: lectures | count(it)}
courses.{x: term.(name)}
```

- A pipe binds `it` to its left-hand value as a whole and iterates nothing, so a
  reference crossing it changes nothing: 3 per course.
- `term` is a single struct, lifted to `(C)`. The value projection over
  it iterates nothing beyond `K`, and `name` is `term`'s field:
  `"Spring 2026"` per course.

## Changes in meaning from main

- A table named inside a projection over itself is the whole table
  (walk-throughs 5, 6, 8 and 9). This is the point of the rule. Main
  read it as the current element at some depths and the whole table at
  others.
- A nested list of an enclosing element, read inside a projection over
  that same list, is the whole list (walk-through 4).
- Queries that crashed or were rejected for a repeated alignment now
  run (walk-through 7).
- #58's changes are kept: a field of an outer current element is that
  element's field at any depth (walk-throughs 2 and 3).

The implementation PR will count each kind with the before/after
comparison over `python/tests/queries.py`, plus the 16,080 queries used
for #58 (the annotator tests' error lists and generated queries over
the test catalog).

## Open questions

- The name and display of `FreshAlignmentNode`. It appears in the LQP
  text, `nql/tooling/plan_graph.py` and the web playground's node
  types.
- Hover types show the fresh alignments as further letters. Nothing
  needs to change there, but they may surprise a reader.
