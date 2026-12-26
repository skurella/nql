---
title: Watch a log that grows
summary: Print errors as they come, keep counts per level and per minute in a table, and stop and start without losing a line.
order: 7
---

# Watch a log that grows

A log file grows; you want the errors as they come, and counts you can look at any time. This
takes the examples' `app.ndjson` and feeds it to a file of our own, in two parts.

```console
$ head -20 app.ndjson > live.ndjson
```

## Errors as they come

`--follow` prints the rows there are, then waits for more. Here `timeout` is your Ctrl-C:

```console
$ timeout -s INT 1 nq --follow 'it[level = "error"].{ts, msg}' 'live.ndjson?infer=true'
{"ts":"2026-09-28T10:08:10Z","msg":"store unreadable"}
{"ts":"2026-09-28T10:53:59Z","msg":"store unreadable"}
```

## Counts

A count is different: each new line changes a number that is already out. Ask `nq` what
keeping it costs:

```console
$ nq explain --follow 'group(it, by: {level}).{level, n: count(value)}' 'live.ndjson?infer=true'
gives    rows that come, change and go
keeps    grows with the number of `level`  a running total, for count(value)
         grows with the number of `level`  the groups' keys, for group(it, by: {level})
final    never: 'it' has no event time, so that nothing says when no more of its rows come: give it event_time and lateness
follows  it as rows are appended; no rows are kept
```

One entry per level, whatever the size of the log, and none of the lines. So keep them. A
[view](../docs/views.md) is a query and a place, and `levels.yaml` has three:

```yaml
# nq.yaml
sources:
  log: {path: live.ndjson, type: "struct(ts: timestamp, level: text, msg: text)"}
queries:
  errors: 'log[level = "error"].{ts, msg}'
  per_level: 'group(log, by: {level}).{level, n: count(value)}'
  per_minute: |
    group(log, by: {minute: truncate(ts, "minute")})
      .{minute, n: count(value), errors: count(value[level = "error"])}
views:
  errors: {to: out/errors.ndjson}
  per_level: {to: {package: sqlite, path: out/log.db, table: per_level, key: [level]}}
  per_minute: {to: {package: sqlite, path: out/log.db, table: per_minute, key: [minute]}}
state: out/state
```

`per_minute` is a window: the minute is a group key like any other.

```console
$ nq run --once --config levels.yaml 2>&1 | sort
errors: 2 rows, up to date
errors: wrote 2 rows to out/errors.ndjson
per_level: 3 rows, up to date
per_level: wrote 3 rows to per_level of out/log.db
per_minute: 20 rows, up to date
per_minute: wrote 20 rows to per_minute of out/log.db
$ nq 'it.per_level.{level, n}' out/log.db
[{"level": "error", "n": 2}, {"level": "info", "n": 16}, {"level": "warn", "n": 2}]
$ nq 'it.per_minute[errors > 0].{minute, n, errors}' out/log.db -t table
minute               n  errors
───────────────────  ─  ──────
2026-09-28T10:08:00  1       1
2026-09-28T10:53:00  1       1
```

The tables are plain SQLite; anything that reads SQLite reads them.

## Stop and start

`nq run` has ended. The log goes on without it:

```console
$ tail -n +21 app.ndjson >> live.ndjson
```

Start it again. `state: out/state` holds where each view was, so it reads the new lines only
and writes the rows they change. Nothing is counted twice, also if it had been killed:

```console
$ nq run --once --config levels.yaml 2>&1 | sort
errors: 4 rows, up to date
errors: wrote 2 rows to out/errors.ndjson
per_level: 3 rows, up to date
per_level: wrote 3 rows to per_level of out/log.db
per_minute: 40 rows, up to date
per_minute: wrote 21 rows to per_minute of out/log.db
$ nq 'it.per_level.{level, n}' out/log.db
[{"level": "error", "n": 4}, {"level": "info", "n": 30}, {"level": "warn", "n": 8}]
$ nq 'count(it)' out/errors.ndjson
4
```

Leave out `--once` and `nq run` stays, and each line that is appended shows in the tables at
once. A changed query is another view: `--rebuild` [starts it over](../docs/views.md#stopping-and-starting-again).
