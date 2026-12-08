---
type: language
title: "The enclosing context"
summary: "An expression is evaluated once per row of its enclosing context `K`: the rows of the nearest step or function's struct argument around it."
status: implemented
---

# The enclosing context

An expression is evaluated once per row of its **enclosing context**,
written `K`: the rows of the nearest [step](steps.md) (a dot's body,
projection, value projection or filter) or function's struct argument
that encloses it in the query. When none does, the expression is
evaluated once.

In `courses.{n: count(lectures)}`, the field `n` is enclosed by the
projection over `courses`: its context is the courses, and
`count(lectures)` is evaluated once per course. In
`courses.lectures.{week}`, the context of `week` is each lecture of
each course.

Inside `K`, every expression has one value per row of `K`. A value
that is a list in each row stays a list there: in
`courses.{weeks: lectures.week}`, `lectures.week` is one list of weeks
per course.

The rules of the language are stated per row of `K`. Evaluating a
query inside one more step runs the same expression once per row
more: `count(lectures)` counts one course's lectures in
`courses.{n: count(lectures)}` and in `courses[count(lectures) > 2]`
alike. Its meaning changes only where the step's names hide names it
uses: `count(students)` counts the catalog's students, and the list
`[1, 2]` in `{students: [1, 2]}.(count(students))`.

## Immediate elements

The **immediate elements** of a list are the elements one list level
down from where it starts in each row of `K`: for
`arr = [[1, 2], [3]]` at the top level, `[1, 2]` and `[3]`, not the
numbers. Aggregates and `group` act on the immediate elements of their
input, and a [step](steps.md) of a path on those of what it follows.
Nothing reaches further down on its own: [`flatten`](flatten.md) is
the only way to concatenate list levels.

## Names and the context

A name read in rows nested more deeply than the rows it was
introduced for is broadcast: the same value in every one of them.
[Names](names.md#what-a-name-denotes) has the rule.
