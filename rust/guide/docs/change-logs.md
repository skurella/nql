---
title: Logs of changes
summary: A value and what happens to it, as lines of JSON you can read back, query and replay.
order: 28
section: Keeping results current
---

# Logs of changes

A **change** says what became different in a value: a row added, removed or moved, or a field
of a row set to something else, however deep. A log of changes is the value, then its changes,
one JSON line each. `nq` writes one where the place is `*.changes`, or `-t changes`, and reads
one as the value it holds.

The examples' `changes.yaml` keeps the number of lines per level as a log:

```console
$ head -3 app.ndjson > live.ndjson
$ nq run --once --config changes.yaml
levels: 2 rows, up to date
levels: wrote 1 message to out/levels.changes
$ head -8 app.ndjson | tail -5 >> live.ndjson
$ nq run --once --config changes.yaml
levels: 2 rows, up to date
levels: wrote 1 message to out/levels.changes
$ head -9 app.ndjson | tail -1 >> live.ndjson
$ nq run --once --config changes.yaml
levels: 3 rows, up to date
levels: wrote 1 message to out/levels.changes
$ sed -E 's/"stream":"[^"]*"/"stream":"…"/g; s/,"#":"[^"]*"//; s/,"tail":-?[0-9]+//' out/levels.changes
{"nql":1,"stream":"…","type":"list(struct(level: text, n: int))"}
{"n":0,"at":{"log":{"byte":396}},"set":{"rows":[[["info"],{"level":"info","n":2},0],[["error"],{"level":"error","n":1},101]]}}
{"nql":1,"stream":"…","type":"list(struct(level: text, n: int))","after":{"stream":"…","n":0}}
{"n":1,"at":{"log":{"byte":955}},"change":{"each":[[["info"],{"in":{"n":{"set":7}}}]]}}
{"nql":1,"stream":"…","type":"list(struct(level: text, n: int))","after":{"stream":"…","n":1}}
{"n":2,"at":{"log":{"byte":1075}},"change":{"each":[[["warn"],{"add":{"level":"warn","n":1}},955]]}}
```

The names of the runs and two more internal fields are cut out above.

- The first line of each run is a **header**: the type, a name for the run and, after the first,
  which message it goes on from.
- `n` counts the messages. A reader refuses a gap.
- `at` says where each source had been read up to.
- `set` is the whole value; `change` says what became different. Here the list is told apart by
  its ids, the groups' keys: `["info"]` has its `n` set to 7, and `["warn"]` is added.

## As a value

A log is a source like any other. It reads as the value after its last change:

```console
$ nq it out/levels.changes
[{"level": "info", "n": 7}, {"level": "error", "n": 1}, {"level": "warn", "n": 1}]
$ nq 'it[n > 1]' out/levels.changes
[{"level": "info", "n": 7}]
```

Followed, it keeps up as the log grows. That is how one process holds what another computes:
[`nq --follow … -t changes | nq --follow it changes:-`](following.md#changes-on-standard-output).

## The changes themselves

What a value *was* is not a function of what it is, so a query has no `changes()`: what changed
would depend on when following started and how commits fell together. A log pins it down. With
`raw: true` a source gives the changes as a list, one row for each element that changed: `n`,
`op` (`snapshot`, `insert`, `update`, `delete`), `id`, the row `before` and `after`, and the
positions `at`.

```console
$ nq 'history.{n, op, before, after}' --config changes.yaml -t ndjson
{"n":0,"op":"snapshot","before":null,"after":{"level":"info","n":2}}
{"n":0,"op":"snapshot","before":null,"after":{"level":"error","n":1}}
{"n":1,"op":"update","before":{"level":"info","n":2},"after":{"level":"info","n":7}}
{"n":2,"op":"insert","before":null,"after":{"level":"warn","n":1}}
```

Which levels went past 5 lines?

```console
$ nq 'history[(before.n ?? 0) <= 5 and after.n > 5].{n, after.level}' --config changes.yaml
[{"n": 1, "level": "info"}]
```

How did each count grow?

```console
$ nq 'group(history, by: {id}).{id, counts: value.after.n}' --config changes.yaml
[
  {"id": ["info"], "counts": [2, 7]},
  {"id": ["error"], "counts": [1]},
  {"id": ["warn"], "counts": [1]}
]
```

What was the table after the first run? The last change of each id up to then, without the
deleted ones:

```console
$ nq '(group(history[n <= 0], by: {id}).{last: value[-1]})[(last.op != "delete") ?? false].(last.after)' --config changes.yaml
[{"level": "info", "n": 2}, {"level": "error", "n": 1}]
```

A query over the changes is kept current like any other, so it can be a view: `every: commit`
makes each commit of a source a message of its own.
