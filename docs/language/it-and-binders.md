---
type: language
title: "`it` and binders"
summary: "`it` names the current element of a step or function's struct argument; a binder `c =>` gives it another name that nested steps can reach."
status: implemented
---

# `it` and binders

In a projection or filter, `it` names the current element. For example,
`nums->(it * 2)` doubles each number. A binder names an input for use in
a nested step. Suppose a course titled `Algebra` has a lecture titled
`Matrices`. This query returns both titles for each lecture:

```
courses->(c => lectures->{lecture_title: title, course_title: c.title})
```

For that lecture, `title` gives `Matrices`. The binder `c` names the
enclosing course, so `c.title` gives `Algebra`. [Names](names.md) describes how bare field names resolve.

## What is bound

| Where | The bound value |
| --- | --- |
| The struct of a struct projection, a `group` `by:` struct included, the body of a projection `(e)` and the list literal of a step `xs->[…]` | The value the step is applied to: `x` after `.`, the current element of `xs` after `->`. |
| A filter predicate `x[p]` | The element being tested. |
| The body of a pipe `x \| e` | `x` as a whole ([pipe](pipe.md)). |
| A `group` `into:` struct | The group's elements ([group](group.md)). |

The value is bound whether or not the element is a struct
(`students->cohort[it >= 2024]`), and a struct literal inside reads it
too (`students | {n: count(it)}`).

The bound name is `it`, or `c` when a **binder** `c =>` is written at
the start of a struct projection's or function argument's struct, a
projection's body, a list literal step, a filter predicate or a pipe's body
(`courses->{c => …}`, `group(x, by: {…}, into: {g => …})`,
`courses->(c => …)`, `results[r => …]`, `x | xs => …`). A binder still
lets the element's fields resolve by name.

- A bound name is found before the element's
  fields. A binder's name is found from a nested step too, like any
  outer name: `courses->(c => lectures->{t: c.title})` reads each
  course's title, paired with its lectures. A name introduced nearer (an
  inner binder, a field of the inner element, a sibling) shadows it.
- `it` is a reserved word — it cannot name a field, an argument or a function.
  `it =>` is the same as no binder. `it` names nothing where the nearest
  construct that binds a name has a binder with another name: in
  `courses->(c => it.title)` it is an annotation error, while an inner
  step without a binder binds it again
  (`courses->(c => lectures->{w: it.week})`). Using it outside any
  projection, function argument, filter predicate or
  pipe body is an annotation error.
- Without a binder, an outer element is reached through a sibling:
  `courses->{c: it, x: lectures->{t: c.title}}`.
