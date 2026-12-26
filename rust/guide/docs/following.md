---
title: Follow a query
summary: Keep a query's result current as its inputs change, and see what that costs.
order: 24
section: Keeping results current
---

# Follow a query

`--follow` runs a query and then keeps its result current. It ends at Ctrl-C, or when its
input ends.

```console
$ head -20 app.ndjson | nq --follow 'it[level::text = "error"].{ts, status}'
{"ts":"2026-09-28T10:08:10Z","status":500}
{"ts":"2026-09-28T10:53:59Z","status":500}
```

Here a pipe ends, so `nq` does. Over a file it waits for appended lines. `timeout -s INT`
stands in for your Ctrl-C:

```console
$ timeout -s INT 1 nq --follow 'it[level = "error"].msg' 'app.ndjson?infer=true'
"store unreadable"
"store unreadable"
"store unreadable"
"store unreadable"
```

After each step, the result is what the query gives on the input so far. A follow is not
another language: there is nothing to add to the query.

## What can be followed

Inputs that change: lines of JSON (a file or standard input), a CSV file that is appended to, a
[log of changes](change-logs.md), a [Postgres](postgres.md#follow-a-database) database, a
[Kafka](kafka.md) topic and the [clock](event-time.md#the-clock). A Parquet or SQLite source, a
JSON document, or CSV that is gzipped, piped or in several files is read once. It can stand
next to one that changes, but not alone:

```console
$ nq --follow 'sum(sales.units)'
error: nothing this query reads can change: there is nothing to follow (files of JSON lines or CSV, pipes, change logs, Kafka topics, Postgres and the clock can be followed)
```

## Rows that only come

A filter or a projection over a log gives rows that are never taken back. They go on to the
next program as they appear, one JSON value a line, and nothing is kept.

A group, a sum or a sort gives a result that changes, and a pipe cannot take a row back:

```console
$ head -20 app.ndjson | nq --follow 'group(it, by: {level}).{level, n: count(value)}' - -O infer=true
error: the result changes, so it cannot go to a pipe as rows: -t changes writes its changes, -o PLACE keeps a place current
```

On a terminal that is a table that redraws. Elsewhere, ask for the changes or name a place.

## Changes on standard output

`-t changes` writes the result as a [log of changes](change-logs.md): a header, the value, then
each change as it happens. The header names this run, so it differs every time:

```console
$ head -20 app.ndjson | nq --follow 'group(it, by: {level}).{level, n: count(value)}' - -O infer=true -t changes
...
{"n":0,"at":{"it":"2385:5e0bdd6f"},"set":{"rows":[[["info"],{"level":"info","n":16},0],[["error"],{"level":"error","n":2},101],[["warn"],{"level":"warn","n":2},955]]}}
```

Another process reads the log and holds the same value:

```console
$ head -20 app.ndjson | nq --follow 'group(it, by: {level}).{level, n: count(value)}' - -O infer=true -t changes | nq it changes:-
[{"level": "info", "n": 16}, {"level": "error", "n": 2}, {"level": "warn", "n": 2}]
```

The second `nq` can follow too, and can be on another machine: `| ssh other nq --follow it changes:-`.

## A place

`-o` keeps a file, a table or a topic current. [Views](views.md#places) lists the places.

```console
$ head -20 app.ndjson | nq --follow 'group(it, by: {level}).{level, n: count(value)}' - -O infer=true -o levels.csv
wrote 3 rows to levels.csv
$ cat levels.csv
level,n
info,16
error,2
warn,2
```

For many results at once, or to stop and go on, write them as [views](views.md).

## What it will keep

`explain --follow` says what following a query gives and what it has to remember, before you
run it:

```console
$ nq explain --follow 'group(it, by: {level}).{level, n: count(value)}' 'app.ndjson?infer=true'
gives    rows that come, change and go
keeps    grows with the number of `level`  a running total, for count(value)
         grows with the number of `level`  the groups' keys, for group(it, by: {level})
final    never: 'it' has no event time, so that nothing says when no more of its rows come: give it event_time and lateness
follows  it as rows are appended; no rows are kept
$ nq explain --follow 'it[level = "error"].msg' 'app.ndjson?infer=true'
gives    rows that only come
keeps    nothing
final    each row as it comes
follows  it as rows are appended; no rows are kept
```

- **gives**: `rows that only come`, `rows that come, change and go`, or `one value that changes`.
- **keeps**: each thing it remembers, and how it grows. `nothing` costs the same after a billion
  rows. `grows with the number of` a key: one entry per group, however many rows. `grows with
  the input`: every row adds to it. `bounded`: a fixed number of entries.
- **computes again**: parts that work from the whole of a list when one of its elements changes,
  such as [`sessions`](../tutorials/stream-problems.md#sessions).
- **follows**: how each source says what changed, and whether its rows must be kept.

A change costs about as much as what it touches. A new row adds to its group's count; the other
groups and earlier rows are not read. What says `computes again` costs as much as that list.

## Where it is, and why

`nq status` says where each [view](views.md) with a state is: when it last wrote, how far it has
read each source and how far behind that is, and what its state holds, by the part of the query
that keeps it. It reads the state only, so it works while the view runs or after it stopped.

```console
$ head -6 app.ndjson > live.ndjson
$ nq run levels --once --config live.yaml
levels: 2 rows, up to date
levels: wrote 2 rows to levels of out/log.db
$ head -9 app.ndjson | tail -1 >> live.ndjson
$ nq status levels --config live.yaml
...
  source log: at 731, 120 bytes behind
...
```

`nq why` says which source rows a value of a result is made of, and which fields chose them: a
change of any other field leaves the value as it is. The path leads into the result, by names of
fields and, in a list, a row's id, its position or `[field=value]`:

```console
$ nq why levels --config live.yaml '[level=info].n'
5   n: levels
made of
  log  4 rows
       2  {"ts":"2026-09-28T10:12:49Z","level":"info","msg":"redirect"}
       3  {"ts":"2026-09-28T10:14:43Z","level":"info","msg":"redirect"}
       4  {"ts":"2026-09-28T10:15:23Z","level":"info","msg":"redirect"}
       5  {"ts":"2026-09-28T10:20:17Z","level":"info","msg":"redirect"}
chosen by
  log  level
```
