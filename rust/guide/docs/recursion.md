---
title: Recursion
summary: Recurse walks a tree or a graph, such as a git history or a chain of managers.
order: 18
section: The language
---

# Recursion

`recurse(start, step)` applies `step` to what it has reached, again and again, and gives
everything it reached.

```console
$ nq 'recurse(1, n => [n * 2, n * 3], max_depth: 2)'
[1, 2, 3, 4, 6, 9]
```

It starts with `1`, takes the step for each new value, and keeps each value once. The order
is breadth first: the start, then one step away, then two.

## Git history

A commit links to its parents, so walking the history is one step:

```console
$ nq 'recurse(head!, c => c.parents).summary' project
[
  "Fix a slug collision: eight characters",
  "Allow 120 requests a minute",
  "Limit how often a client may ask",
  "Add links with a function",
  "Move the metrics into the package",
  "Merge the hit counts",
  "Move the code into a package",
  "Test the hit counts",
  "Test the slugs",
  "Count the hits of each link",
  "Make slugs from a hash of the URL",
  "Keep links in a file",
  "Serve redirects from memory"
]
```

`head` is optional, since an empty repository has none, so `head!`. A merge has two parents,
and each commit still appears once.

```console
$ nq 'count(recurse(tags[name = "v1.0.0"].commit!, c => c.parents))' project
12
$ nq 'recurse(head!, c => c.parents, max_depth: 2).short' project
["5172300", "1a621f4", "240f9c2"]
$ nq 'tags.{name, commits: count(recurse(commit!, c => c.parents))}' project
[
  {"name": "v0.1.0", "commits": 4},
  {"name": "v0.2.0", "commits": 10},
  {"name": "v1.0.0", "commits": 12},
  {"name": "v1.0.1", "commits": 13}
]
```

Follow only the first parent with `c.parents[:1]`, which skips what a merge brought in:

```console
$ nq 'recurse(head!, c => c.parents[:1]) | count(it)' project
11
```

## Employees

The shop's employees have a manager. `shop.db` turns the foreign key into two links,
`manager` and `employees_by_manager`.

```console
$ nq 'recurse(employees[name = "Luca Ferri"], e => e.manager).name' shop.db
["Luca Ferri", "Ines Duarte", "Grace Lee"]
$ nq 'employees.{name, team: count(recurse(it, e => e.employees_by_manager)) - 1}' shop.db -t table
name          team
────────────  ────
Grace Lee        5
Hugo Brandt      2
Ines Duarte      1
Jonas Berg       0
Kemi Adebayo     0
Luca Ferri       0
```

`recurse` includes the start, hence the `- 1`.

## Depth

To record how deep each row is, carry a field along. The step must give rows of the same
type as the start, and `{…}` keeps only stored fields, not links. So the step finds the
next rows with a filter instead:

```console
$ nq 'recurse(employees[has_value(manager_id) = false].{id, name, depth: 0}, e => employees[manager_id = e.id].{id, name, depth: e.depth + 1}).{name, depth}' shop.db -t table
name          depth
────────────  ─────
Grace Lee         0
Hugo Brandt       1
Ines Duarte       1
Jonas Berg        2
Kemi Adebayo      2
Luca Ferri        2
```

## Cycles and limits

A value reached before is not visited again, so a cycle ends. Rows are the same when all
their stored fields are. A computed field such as `depth` makes each visit new; name what
identifies a row with `distinct: {id}`.

A walk that never ends stops with an error:

```console
$ nq 'recurse(1, n => [n + 1])'
error: recurse did not finish: too many levels

1 | recurse(1, n => [n + 1])
  | ^^^^^^^^^^^^^^^^^^^^^^^^
```

`max_depth:` bounds the number of steps. Only breadth-first order is there, and every level
asks the source once, not once per row.

Coming from SQL, this is `WITH RECURSIVE`, without writing the union and the join.
