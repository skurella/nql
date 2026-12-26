---
title: Data without a schema
summary: What dynamic values do, how to cast them, and how to give a file a type.
order: 17
section: The language
---

# Data without a schema

A JSON file says nothing about its types, so its values are `dynamic`.

```console
$ nq schema events.json
it, events: list(dynamic)
  fields:
    id      int
    user    {name, age?}?
    tags    text | list(text)  (in 3 of 4)
    amount  int | text | list(int) | null
$ nq 'it.{id, tags, amount}' events.json
[
  {"id": 1, "tags": ["new", "vip"], "amount": 10},
  {"id": 2, "tags": "vip", "amount": "12.5"},
  {"id": 3, "tags": null, "amount": null},
  {"id": 4, "tags": [], "amount": [3, 4]}
]
```

`tags` is a list in one row, a text in another and missing in a third. That is fine to read
and to print.

## Steps work, operators do not

```console
$ nq 'it.user.age' events.json
[34, null, null, "41"]
```

A step on a dynamic value reads the field where there is an object and gives null everywhere
else. Operators and functions refuse it, except `??`, `has_value`, `count`, `distinct`,
`single`, `union`, `union_all`, `kind` and `entries`:

```console
$ nq 'it[amount > 5]' events.json
error: operator '>' takes no dynamic value; cast it, e.g. amount::float
or give the input a type: INPUT?infer=true reads one from its rows

1 | it[amount > 5]
  |    ^^^^^^^^^^
```

Say what you expect with a cast:

```console
$ nq 'it[amount::?float > 5].{id, amount}' events.json
[{"id": 1, "amount": 10}, {"id": 2, "amount": "12.5"}]
```

`::?float` gives null where the value is no number (`[3, 4]`) or is missing, and a filter
drops those rows. `::` without `?` would fail the query on such a row:

```console
$ nq 'it.{id, user.age::int}' events.json
error: cannot cast null to int
in row [1]

1 | it.{id, user.age::int}
  |         ^^^^^^^^^^^^^
$ nq 'it.{id, user.age::?int}' events.json
[{"id": 1, "age": 34}, {"id": 2, "age": null}, {"id": 3, "age": null}, {"id": 4, "age": 41}]
```

A text that is a number converts, so `"41"` becomes 41.

A field that does not exist is null, not an error. A typo stays quiet:

```console
$ nq 'it.{id, amont}' events.json
[
  {"id": 1, "amont": null},
  {"id": 2, "amont": null},
  {"id": 3, "amont": null},
  {"id": 4, "amont": null}
]
```

An index and a slice work on an array, like the other steps:

```console
$ nq 'it.orders[0].id' orders.json
"A-1"
$ nq 'it.orders[:2].id' orders.json
["A-1", "A-2"]
```

`group` and `distinct` count the numbers 1 and 1.0 as one value.

## What is in it

```console
$ nq 'it.{id, tags: kind(tags)}' events.json
[
  {"id": 1, "tags": "list"},
  {"id": 2, "tags": "text"},
  {"id": 3, "tags": null},
  {"id": 4, "tags": "list"}
]
$ nq 'entries(it[0].user)' events.json
[{"key": "name", "value": "Ann"}, {"key": "age", "value": 34}]
```

`kind` says `object`, `list`, `text`, `int`, `float`, `decimal` (an integer past 64 bits),
`bool` or `date`, and null gives null. `entries` turns an object into a list of keys and
values. A key that is not a word, such as `+1`, can also be written in backticks, as
`` reactions.`+1` ``, or reached through `entries`:

```console
$ nq 'it.{number, plus: entries(reactions)[key = "+1"].value}' issues.json
[
  {"number": 101, "plus": [7]},
  {"number": 102, "plus": [2]},
  {"number": 103, "plus": null},
  {"number": 104, "plus": [15]},
  {"number": 105, "plus": null}
]
```

## A file and a field of one name

`nq` names each input by its file's stem, and gives the fields of one object as names too.
In `orders.json` the file and a field would both be `orders`; the name is the field's, and
the whole file is `it`:

```console
$ nq 'orders.items.sku' orders.json
[["B-001", "B-002"], "B-003", ["B-001", "B-004"], []]
$ nq 'it.orders.items.sku' orders.json
[["B-001", "B-002"], "B-003", ["B-001", "B-004"], []]
```

## Give the rows a type

Cast the whole list, and the rest of the query is typed. Extra fields are dropped and missing
ones are null.

```console
$ nq 'it::list(struct(level: text, status: int?)) | count(it[level = "error"])' logs.jsonl
2
```

Or give the type to the file, with the option `type`:

```console
$ nq 'group(it, by: {level}, into: {n: count(it)})' 'logs.jsonl?type=struct(level: text, status: int?)'
[{"level": "info", "n": 4}, {"level": "warn", "n": 1}, {"level": "error", "n": 2}]
```

`infer: true` reads the file first and makes a type of what it finds. Where rows disagree,
the field stays `dynamic?`.

```console
$ nq schema 'logs.jsonl?infer=true'
it, logs: list(logs)

logs
  ts             text
  level          text
  msg            text
  port           int?
  status         dynamic?
  duration_ms    dynamic?
  error          dynamic?
```

`group` needs typed rows, so one of these three, or cast the key first:

```console
$ nq 'group(it.{level: level::text}, by: {level}, into: {n: count(it)})' logs.jsonl
[{"level": "info", "n": 4}, {"level": "warn", "n": 1}, {"level": "error", "n": 2}]
```

## Not yet

- `??` does not work on lists.
- A cast between two struct types is refused.
