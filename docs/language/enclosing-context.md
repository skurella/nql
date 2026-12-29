---
type: language
title: "The enclosing context"
summary: "An expression is evaluated once per row of its enclosing context `K`: the rows of the nearest step or function's struct argument around it."
status: implemented
---

# The enclosing context

An expression is evaluated once per row of its **enclosing context**,
written `K`: the rows of the nearest [step](steps.md) (a dot's body,
projection or filter) or function's struct argument
that encloses it in the query. When none does, the expression is
evaluated once.

In `courses->{n: count(lectures)}`, the field `n` is enclosed by the
struct projection over `courses`: its context is the courses, and
`count(lectures)` is evaluated once per course. In
`courses->(lectures->{week})`, the context of `week` is each lecture of
each course.

Inside `K`, every expression has one value per row of `K`. A value
that is a list in each row stays a list there: in
`courses->{weeks: lectures->week}`, `lectures->week` is one list of weeks
per course.

The rules of the language are stated for one row of `K`, so an
expression means the same wherever it is placed. `count(lectures)`
counts the lectures of one course, whether it is a field
(`courses->{n: count(lectures)}`) or a filter predicate
(`courses[count(lectures) > 2]`).

The one exception is shadowing: a step can introduce a name that the
expression already uses, and the expression then reads the step's
value. At the top level, `count(students)` counts the `students`
table. In `{students: [1, 2]}.(count(students))`, the struct's field
`students` shadows the table, so the result is `2`.

## Immediate elements

The **immediate elements** of a list are the elements one list level
down from where it starts in each row of `K`: for
`arr = [[1, 2], [3]]` at the top level, `[1, 2]` and `[3]`, not the
numbers. Aggregates and `group` act on the immediate elements of their
input, and a [`->` step](steps.md) of a path on those of what it follows.
Nothing reaches further down on its own: a `->` step joins one list level
([steps](steps.md#--puts-the-results-into-one-list)), and [`flatten`](flatten.md) every one.

## Names and the context

A name read in rows nested more deeply than the rows it was
introduced for is broadcast: the same value in every one of them.
[Names](names.md#what-a-name-denotes) has the rule.
