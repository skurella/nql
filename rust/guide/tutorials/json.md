---
title: Query JSON like jq, then beyond
summary: Read events, issues and logs, fix their types, and write a typed report to CSV.
order: 1
---

# Query JSON like jq, then beyond

Three files from [`rust/examples/`](../../examples): `events.json` (rows that disagree),
`issues.json` (an issue tracker's export) and `logs.jsonl` (one value per line). If `nq` is
not built yet, see [Start here](../docs/start.md).

## Read

With one input, `it` is its contents.

```console
$ nq 'it.{id, user: user.name}' events.json
[
  {"id": 1, "user": "Ann"},
  {"id": 2, "user": "Bob"},
  {"id": 3, "user": null},
  {"id": 4, "user": "Cy"}
]
```

In `jq` this is `[.[] | {id, user: .user.name}]`. Two differences: you do not write `[]`,
and a step on a list stays a list.

A missing field, or a step on something that is not an object, gives null:

```console
$ nq 'it.user.age' events.json
[34, null, null, "41"]
```

## Filter

Values from JSON have no fixed type (`dynamic`). To compare one, say what it is:

```console
$ nq 'it[level::text = "error"].{ts, msg, error}' logs.jsonl
[
  {
    "ts": "2026-11-27T10:00:09Z",
    "msg": "GET /orders",
    "error": {"type": "Timeout", "detail": "db"}
  },
  {"ts": "2026-11-27T10:00:12Z", "msg": "POST /login", "error": "bad password"}
]
```

`jq` would be `select(.level == "error")`. In `nq`, `error` is an object in one row and a
text in another, and both print as they are.

```console
$ nq 'it[state::text = "open"].{number, title, author: user.login}' issues.json
[
  {"number": 101, "title": "Crash when the config file is empty", "author": "maria"},
  {"number": 103, "title": "Docs: typo in the install guide", "author": "docs-bot"},
  {"number": 104, "title": "Memory grows without bound in watch mode", "author": "sam"}
]
```

## Cope with mixed data

`amount` in `events.json` is a number, a text, a list or null:

```console
$ nq 'it.{id, amount, kind: kind(amount)}' events.json
[
  {"id": 1, "amount": 10, "kind": "int"},
  {"id": 2, "amount": "12.5", "kind": "text"},
  {"id": 3, "amount": null, "kind": null},
  {"id": 4, "amount": [3, 4], "kind": "list"}
]
```

`::?float` converts what can be converted and gives null for the rest. `sum` skips the nulls:

```console
$ nq 'it.{id, amount: amount::?float}' events.json
[
  {"id": 1, "amount": 10.0},
  {"id": 2, "amount": 12.5},
  {"id": 3, "amount": null},
  {"id": 4, "amount": null}
]
$ nq 'sum(it.{a: amount::?float}.a)' events.json
22.5
```

`jq` needs `[.[] | .amount | numbers] | add`, which also loses the `"12.5"`.

A label in `issues.json` is an object in one issue and a bare text in another:

```console
$ nq 'it.{number, names: labels.name}' issues.json
[
  {"number": 101, "names": ["bug", "good first issue"]},
  {"number": 102, "names": [null]},
  {"number": 103, "names": []},
  {"number": 104, "names": ["bug", "performance"]},
  {"number": 105, "names": "enhancement"}
]
```

`labels.name` is null for a text and a single value for a lone object. There is no
conditional to pick between the two shapes yet. To look at shapes, use `kind`.

## Group

`group` needs a typed list. Give the file's rows a type with a cast, and name only what you
need:

```console
$ nq 'it::list(struct(number: int, state: text, comments: int?))' issues.json
[
  {"number": 101, "state": "open", "comments": 4},
  {"number": 102, "state": "closed", "comments": 12},
  {"number": 103, "state": "open", "comments": 0},
  {"number": 104, "state": "open", "comments": 9},
  {"number": 105, "state": "closed", "comments": null}
]
$ nq 'group(it::list(struct(number: int, state: text, comments: int?)), by: {state}, into: {issues: count(it), comments: sum(comments)})' issues.json
[{"state": "open", "issues": 3, "comments": 13}, {"state": "closed", "issues": 2, "comments": 12}]
```

The text `"12"` became the number 12, and the missing `comments` is null, which `sum` skips.
Now the types are checked. A typo is an error before anything runs:

```console
$ nq 'it::list(struct(number: int, state: text)) | it.{stat}' issues.json
error: name 'stat' not in scope
names here: state, it, number, issues, repo, shop, deploys, sales, releases

1 | it::list(struct(number: int, state: text)) | it.{stat}
  |                                                  ^^^^
```

On the raw file the same typo would be a column of nulls.

## A report in CSV

Pick the fields, give each a type, group, and write the result:

```console
$ nq 'it.{level: level::text, ms: duration_ms::?float} | group(it, by: {level}, into: {requests: count(it), slowest: max(ms), mean_ms: round(avg(ms), 1)})' logs.jsonl -o report.csv
wrote 3 rows to report.csv
$ cat report.csv
level,requests,slowest,mean_ms
info,4,88.5,36.5
warn,1,340.0,340.0
error,2,1203.0,1203.0
```

`-o` picks the format from the file name. `-o report.parquet` would keep the types.

## Next

- [Data without a schema](../docs/dynamic.md): all the ways to give data a type.
- [The JSON package](../docs/json.md): options such as `infer` and `type`.
- [Join a repository, a database and a file](across.md).
