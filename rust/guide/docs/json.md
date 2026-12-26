---
title: JSON and NDJSON
summary: Query JSON documents and logs, typed or not, and follow a growing file.
order: 30
section: Sources
---

# JSON and NDJSON

```console
$ nq 'it[level::text = "error"].{ts, status}' app.ndjson -t ndjson
{"ts":"2026-09-28T10:08:10Z","status":500}
{"ts":"2026-09-28T10:53:59Z","status":500}
{"ts":"2026-09-28T11:21:49Z","status":500}
{"ts":"2026-09-28T11:49:42Z","status":500}
```

`.json`, `.ndjson`, `.jsonl`, their `.gz` forms and standard input. A glob
(`'logs/*.ndjson'`) or a directory (`json:logs`) is one list: the lines and
array elements of its files, in name order. A JSON
document that is an array is a list of its elements. An object is one value, and
its fields are names. A `.ndjson` or `.jsonl` file is a list with one value per
line.

## Without a type

A JSON value is `dynamic`: it says what it is as it is read. Steps work on it,
and anything that computes needs a cast. See [dynamic](dynamic.md).

```console
$ nq 'it[amount > 5].id' events.json
error: operator '>' takes no dynamic value; cast it, e.g. amount::float
or give the input a type: INPUT?infer=true reads one from its rows

1 | it[amount > 5].id
  |    ^^^^^^^^^^
$ nq 'it[amount::float > 5].id' events.json
error: cannot cast null to float
in row [2]

1 | it[amount::float > 5].id
  |    ^^^^^^^^^^^^^
```

The `amount` of one event is null and of another a list, and neither is a
`float`. A cast does not skip them. Test the kind first:

```console
$ nq 'it[kind(amount) = "int"].{id, n: amount::int}' events.json
[{"id": 1, "n": 10}]
```

`nq schema` reads the file and lists what it holds, and how often:

```console
$ nq schema events.json
it, events: list(dynamic)
  fields:
    id      int
    user    {name, age?}?
    tags    text | list(text)  (in 3 of 4)
    amount  int | text | list(int) | null
```

## With a type

`infer` reads the file first and gives it a type. A field that only some rows
have is optional, and one with several kinds of value stays `dynamic`.

```console
$ nq schema events.json -O infer=true
it, events: list(events)

events
  id        int
  user      {name: text, age: dynamic?}?
  tags      dynamic?
  amount    dynamic?
$ nq 'sum(it.ms)' app.ndjson -O infer=true
2461
```

`infer=1000` reads that many rows. A later row that does not fit is an error.

`type` says the type of each row yourself. It is written in NQL, and fields you
leave out are not read:

```console
$ nq 'it[:2]' app.ndjson -O 'type=struct(ts: timestamp, level: text, port: int?)'
[
  {"ts": "2026-09-28T10:05:11Z", "level": "info", "port": 8080},
  {"ts": "2026-09-28T10:08:10Z", "level": "error", "port": null}
]
```

In `nq.yaml` it is `type:`, as in `{package: json, path: app.ndjson, type:
"struct(level: text)"}`.

A value that does not fit is an error with the line:

```console
$ nq 'it' app.ndjson -O 'type=struct(level: int)'
error: app.ndjson:1: level: cannot cast "info" to int
```

## Options

| Option | |
| --- | --- |
| `lines` | one value per line; default from the extension, else detected |
| `type` | the type of each row, in NQL |
| `infer` | `true`, or a number of rows |
| `follow` | wait for appended lines (also `--follow`) |
| `compact` | writing: no spaces or new lines inside a value |

## Types

| JSON | `dynamic` | Also reads as, with `type` |
| --- | --- | --- |
| `true`, `false` | `bool` | |
| a whole number | `int`; `decimal` past 64 bits | `float`, `decimal` |
| a number with a point or exponent | `float` | `decimal`, which keeps every digit |
| a string | `text` | `date`, `timestamp` (taken to UTC) |
| `null` | null | any optional type |
| an array | a list | `list(T)` |
| an object | an object | a struct |

Written back, a `date` or `timestamp` is its text, `bytes` are base64, and NaN
and infinities are `null`.

## Following

```console no-run
$ nq 'it[level::text = "error"].{ts, msg}' app.ndjson --follow
```

Rows are printed as lines arrive, until Ctrl-C. Only filters and projections
work. A query with a total is refused.

## What is pushed down

Nothing. The file is read line by line, so a filter or `count` over a file
larger than memory works, but every line is parsed. A query that needs all rows
at once, such as `sort`, holds them all.

## Not supported

- No JSONPath, and no comments or trailing commas in the input.
- A `.json` array is read whole before the first row when it has no type.
- A null line in NDJSON is an error value unless the type is `dynamic?`.
