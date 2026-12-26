---
title: Optional values and errors
summary: Null, types with ?, the operators ?? and !, has_value, and errors that are values.
order: 15
section: The language
---

# Optional values and errors

A type says whether it can be null. `text?` can, `text` cannot.

```console
$ nq schema shop.db
...
customers
  id         integer
  name       text
  country    text
  email      text?
  phone      text?
  joined     date
  orders   → list(orders)
...
```

Null is a value that is missing. It comes from data, from a step on a missing value, from an
index out of range and from `min`, `max` and `avg` of an empty list. There is no way to
write it.

## Null passes through

```console
$ nq 'customers.{name, shout: upper(email)}' shop.db -t table
name           shout
─────────────  ──────────────────
Ada Byron      ADA@EXAMPLE.COM
Bruno Keller   BRUNO@EXAMPLE.COM
Chiara Rossi   CHIARA@EXAMPLE.COM
Dmitri Volkov  -
Élise Martin   ELISE@EXAMPLE.COM
Farid Haddad   FARID@EXAMPLE.COM
```

A step, operator or function on a missing value gives a missing value. The result is
optional too:

```console
$ nq 'customers.{shout: upper(email)}' shop.db --type
list({shout: text?})
```

This differs from SQL in one place that matters: the type tells you where null can be, so it
cannot surprise you three steps later.

## has_value, ?? and !

```console
$ nq 'customers.{name, has: has_value(email)}' shop.db -t table
name           has
─────────────  ─────
Ada Byron      true
Bruno Keller   true
Chiara Rossi   true
Dmitri Volkov  false
Élise Martin   true
Farid Haddad   true
$ nq 'customers.{name, contact: phone ?? email ?? "(none)"}' shop.db -t table
name           contact
─────────────  ─────────────────
Ada Byron      +44 20 7946 0001
Bruno Keller   bruno@example.com
Chiara Rossi   +39 06 5550 0102
Dmitri Volkov  (none)
Élise Martin   +33 1 55 50 01 03
Farid Haddad   farid@example.com
```

`has_value(x)` tests for a value. `a ?? b` is `a`, or `b` where `a` is null. `??` binds
tighter than `=` and looser than `+`.

`x!` says the value is there, and fails if it is not:

```console
$ nq 'customers.{name, email: email!}' shop.db
error: 'sqlite.text' is not optional, but found null
in row [3]

1 | customers.{name, email: email!}
  |                         ^^^^^^
```

Use `!` after a filter that already removed the nulls:

```console
$ nq 'customers[has_value(email)].{name, domain: split(email!, "@")[1]}' shop.db -t table
name          domain
────────────  ───────────
Ada Byron     example.com
Bruno Keller  example.com
Chiara Rossi  example.com
Élise Martin  example.com
Farid Haddad  example.com
```

A filter does not change the type: after `[has_value(email)]`, `email` is still `text?`.

## Null is skipped

One rule covers most of it: null is skipped, by steps, filters and aggregates. `count`
counts it, and arithmetic on it gives null.

A step on a missing value is skipped, as above. A filter drops an element whose condition
is null:

```console
$ nq 'customers[email = "bruno@example.com"].name' shop.db
["Bruno Keller"]
$ nq 'customers[(email != "ada@example.com") ?? true].name' shop.db
["Bruno Keller", "Chiara Rossi", "Dmitri Volkov", "Élise Martin", "Farid Haddad"]
```

`email != "ada@example.com"` is null for Dmitri, who has no email. Alone it drops them;
`?? true` keeps them.

`sum`, `avg`, `min`, `max`, `any` and `all` act on the values that are there. `count` counts
every element:

```console
$ nq '{rows: count(orders.shipped_at), last: max(orders.shipped_at)}' shop.db
{"rows": 10, "last": "2025-03-07T12:00:00"}
$ nq 'count(orders[has_value(shipped_at)])' shop.db
5
```

So an average of a column with many nulls looks like any other. Count the values where that
matters.

`and` and `or` follow SQL: `false and null` is false, `true or null` is true, `true and null`
is null.

## Errors are values

An error such as a division by zero, a failed cast or `!` on null belongs to the value that
failed, not to the query. The query fails only if the result needs that value.

```console
$ nq '{a: 1 // 0, b: 2}.b'
2
$ nq 'count([1, 2].(it // (it - 1)))'
2
$ nq '[1, 2].(it // (it - 1))'
error: division by zero
in row [0]

1 | [1, 2].(it // (it - 1))
  |         ^^^^^^^^^^^^^^
```

The first never reads `a`, and `count` does not read its elements. The third needs both.
A filter that drops the failed element drops its error:

```console
$ nq '([1, 2].{x: it, y: 10 // (it - 1)})[x > 1]'
[{"x": 2, "y": 10}]
```

There is no `try` and no way to ask whether a value failed. For a cast, `::?` gives null
instead of an error, see [Casts](casts.md).

```console
$ nq '["1", "x"].(it::?int ?? 0)'
[1, 0]
```
