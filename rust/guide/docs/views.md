---
title: Views
summary: nq run keeps the views of nq.yaml current, in files, databases and topics, and goes on after a restart.
order: 25
section: Keeping results current
---

# Views

A view is a query and the place its result is kept. `nq run` keeps every view of
[`nq.yaml`](config.md) current; `nq run NAME…` keeps some.

The examples' `live.yaml` has two views of a log:

```yaml
# nq.yaml
sources:
  log: {path: live.ndjson, type: "struct(ts: timestamp, level: text, msg: text)"}
queries:
  errors: 'log[level = "error"].{ts, msg}'
  levels: 'group(log, by: {level}).{level, n: count(value)}'
views:
  errors: {to: out/errors.ndjson}
  levels: {to: {package: sqlite, path: out/log.db, table: levels, key: [level]}}
state: out/state
```

`--once` ends when the views have caught up with their sources; without it `nq run` waits for
more until Ctrl-C.

```console
$ head -6 app.ndjson > live.ndjson
$ nq run errors --once --config live.yaml
errors: 1 row, up to date
errors: wrote 1 row to out/errors.ndjson
$ nq run levels --once --config live.yaml
levels: 2 rows, up to date
levels: wrote 2 rows to levels of out/log.db
$ nq 'it.levels.{level, n}' out/log.db
[{"level": "error", "n": 1}, {"level": "info", "n": 5}]
```

More lines arrive, and the next run goes on where the last one stopped. It reads the new
lines only, and writes only what they changed:

```console
$ head -12 app.ndjson | tail -6 >> live.ndjson
$ nq run errors --once --config live.yaml
errors: 1 row, up to date
errors: wrote 0 rows to out/errors.ndjson
$ nq run levels --once --config live.yaml
levels: 3 rows, up to date
levels: wrote 2 rows to levels of out/log.db
$ nq 'it.levels.{level, n}' out/log.db
[{"level": "error", "n": 1}, {"level": "info", "n": 10}, {"level": "warn", "n": 1}]
```

## `views:`

| Key | |
| --- | --- |
| `query` | the name of a query, or a query; by default the query with the view's name |
| `to` | the place: a location, options by name, or the name of a sink |
| `every` | how often: see [below](#every) |
| `state` | where this view goes on from, in place of the file's `state:` |

## Places

| `to:` | Kept as |
| --- | --- |
| `out/x.ndjson`, rows that [only come](following.md#rows-that-only-come) | lines appended, with a file `x.ndjson.nq` beside it that says how far they go |
| `out/x.ndjson`, `x.json`, `x.csv`, `x.parquet` | the whole result, written again after a change |
| `{package: sqlite, path: x.db, table: t}` | a [table](sqlite.md#keep-a-table-current), changed row by row |
| `{package: postgres, url: …, table: t}` | the same, in [Postgres](postgres.md#keep-a-table-current) |
| `kafka://host:9092/topic` | a [topic](kafka.md#keep-a-topic-current) |
| `out/x.changes`, or `changes:-` for standard output | a [log of changes](change-logs.md) |

`nq run` makes a directory a file needs and is not there, saying so. Two views cannot be kept in one file, table or topic. A table's rows are told apart by their own
columns where the query carries through what names them, as a table's primary key or all the
fields of a group's key: those are the table's primary key. Else `nq` adds a column `nq_id`, and
`key:` names columns that are unique.

## `final`

`final: true` gives the place each row once, when nothing that can still come would change it,
and then forgets what the row needed: the view's rows are only added. It suits a file of lines
or a plain topic. It needs [event time](event-time.md#final-rows), and `nq run --once` leaves
the rows that are still open for the next run.

```yaml
# nq.yaml
sources:
  clicks: {path: clicks.ndjson, type: "struct(user: text, ts: timestamp)", event_time: ts, lateness: 1m}
views:
  per_minute:
    query: 'group(clicks, by: {minute: truncate(ts, "minute")}).{minute, n: count(value)}'
    to: per_minute.ndjson
    final: true
```

## `every`

A file that is written whole is written at most every second; `every: 10s` waits longer.
With a state, `every` is the least time between two commits. `every: commit` passes each
commit of a source on by itself, so that a Postgres transaction is one change of the place.

## Stopping and starting again

`state:` names a directory, or a database, where each view keeps what it needs to go on: what
it has computed, the position of each source, and the change it last gave its place.

- **Without a state**, a run starts over: it reads its sources from the start and replaces
  what the place holds.
- **With a state**, a view that is stopped or killed goes on. A table, a topic, a change log
  and an appended file get each change once: nothing is lost and nothing twice. A file that is
  written whole is written again from the result.

That holds as long as the sources can be read on from there: a file that only grows, a
[Postgres slot](postgres.md#follow-a-database), a topic that still has its records. A source
that is read once, as a lookup CSV, must hold what it held, or the state is refused.

A state belongs to one query, the types of its sources and its plan. A changed query is
refused:

```console
$ sed -i 's/{level, n: count(value)}/{level, total: count(value)}/' live.yaml
$ nq run levels --once --config live.yaml
levels: the state belongs to another view: the query was `group(log, by: {level}).{level, n: count(value)}` and is `group(log, by: {level}).{level, total: count(value)}`
--rebuild starts it over
```

`--rebuild` forgets the state and starts the view over. A table that `nq` made and whose columns
have changed is made anew; one it did not make is left, unless `replace: true`.

```console
$ nq run levels --once --config live.yaml --rebuild
levels: 3 rows, up to date
levels: wrote 3 rows to levels of out/log.db
$ nq 'it.levels.{level, total}' out/log.db
[{"level": "error", "total": 1}, {"level": "info", "total": 10}, {"level": "warn", "total": 1}]
```

Do not write into a kept table yourself: `nq` changes the rows that change and does not look
at the others. With a state, one process keeps a view at a time; a second one is refused.
