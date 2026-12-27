---
title: Event time
summary: Say which field is a row's time and how late a row may be; windows are group keys.
order: 26
section: Keeping results current
---

# Event time

Rows of a log do not arrive in the order they happened. What to do about that is a fact of the
source, written in `nq.yaml`, never in a query. These are the examples' clicks, one of them
late, one twice and one from 2030:

```console
$ cat clicks.ndjson
{"id":1,"user":"ann","ts":"2026-03-01T10:00:05Z"}
{"id":2,"user":"bob","ts":"2026-03-01T10:00:20Z"}
{"id":3,"user":"ann","ts":"2026-03-01T10:01:10Z"}
{"id":4,"user":"ann","ts":"2026-03-01T10:00:50Z"}
{"id":4,"user":"ann","ts":"2026-03-01T10:00:50Z"}
{"id":5,"user":"bob","ts":"2026-03-01T10:02:30Z"}
{"id":6,"user":"bob","ts":"2026-03-01T10:00:30Z"}
{"id":7,"user":"eve","ts":"2030-01-01T00:00:00Z"}
{"id":8,"user":"ann","ts":"2026-03-01T10:03:00Z"}
```

```yaml
# nq.yaml
sources:
  clicks:
    path: clicks.ndjson
    type: "struct(id: int, user: text, ts: timestamp)"
    event_time: ts
    lateness: 1m
    late: late.ndjson
    max_ahead: 1h
    unique: id
  now: {package: clock, at: "2026-03-01T10:03:00Z"}
queries:
  per_minute: 'group(clicks, by: {minute: truncate(ts, "minute")}).{minute, ids: value.id}'
  recent: 'clicks[ts > add(now, "-2 minutes")].id'
```

```console
$ nq per_minute --config clicks.yaml -t ndjson
{"minute":"2026-03-01T10:00:00Z","ids":[1,2,4]}
{"minute":"2026-03-01T10:01:00Z","ids":[3]}
{"minute":"2026-03-01T10:02:00Z","ids":[5]}
{"minute":"2026-03-01T10:03:00Z","ids":[8]}
clicks: set aside 1 row late, 1 row ahead of the clock, 1 row seen before
```

Click 4 was 20 seconds behind the newest click and counts. Click 6 was two minutes behind, more
than the `lateness`, and is not part of the source. It is in the file `late` names, with the row
from the future:

```console
$ cat late.ndjson
{"id": 6, "ts": "2026-03-01T10:00:30Z", "user": "bob"}
{"id": 7, "ts": "2030-01-01T00:00:00Z", "user": "eve"}
```

A row is written to the file once, however often the source is read again: by another run, a
followed one or after a restart. Which rows it holds, by their places in the source, is noted
beside it, in `late.ndjson.places`. A file that is emptied or deleted is written again.

The rules are the same whether a query runs once or is [followed](following.md), so both give
the same result.

| Fact | |
| --- | --- |
| `event_time` | the field that says when a row happened: a timestamp or date every row has |
| `lateness` | how far behind the newest row a row may be, as `30s` or `"5 minutes"` |
| `late` | a file that late rows, rows ahead of the clock and rows without an event time are appended to |
| `max_ahead` | how far ahead of the clock a row may be |
| `unique` | a field, or a list of fields, that names a row: a copy of it is dropped |
| `idle` | when following: a partition that gives nothing this long stops holding time back |
| `changes: false` | read this source once, and follow only the others |

`lateness` and `unique` need rows that only come, as a log's do; a table's rows can change, and
they are refused there.

A row is a copy of an earlier row of its partition with its id until the partition's watermark,
the newest time in it less the `lateness`, has passed that earlier row's time; without
`lateness`, always, and the ids of all rows are kept.

`unique` holds within a partition, as `lateness` does, so that which copy stays does not depend
on which partition was read first: a producer that sends a row again sends it to the same
partition where the record has a key. A row whose id holds a null is no copy of another.

A source that names an `event_time` says every row has one. A row whose field is null, missing
or not a time, such as a number, is not part of the source: it is set aside and counted, as a
late row is. Anything else that is wrong in a row is the query's business. A table whose rows
can change is read as it is. A CSV file has an event time where its source gives its columns'
[`type`](csv.md#types): no text is taken for a time by itself.

`idle` needs `lateness`. Following a [Kafka](kafka.md) topic, the time of the source is the
least of its partitions'; a quiet partition would hold it back for good.

## Windows

A window is a group key. `truncate` gives the start of the minute, the hour or
`"5 minutes"` a time is in:

```nql
group(clicks, by: {user, start: truncate(ts, "5 minutes")}).{user, start, n: count(value)}
```

Windows that overlap, such as two minutes every minute, come from `windows`, which gives the
starts of all that hold a time. Each row then belongs to several groups:

```console
$ nq 'group(flatten(clicks.(c => windows(c.ts, "2 minutes", "1 minute").(w => {w, id: c.id}))), by: {w}).{w, ids: value.id}' --config clicks.yaml -t ndjson
{"w":"2026-03-01T09:59:00Z","ids":[1,2,4]}
{"w":"2026-03-01T10:00:00Z","ids":[1,2,3,4]}
{"w":"2026-03-01T10:01:00Z","ids":[3,5]}
{"w":"2026-03-01T10:02:00Z","ids":[5,8]}
{"w":"2026-03-01T10:03:00Z","ids":[8]}
clicks: set aside 1 row late, 1 row ahead of the clock, 1 row seen before
```

For a pause that ends a window, see [sessions](../tutorials/stream-problems.md#sessions).

## Final rows

While rows can still come, a followed group changes the rows it has given. `--final`, or
`final: true` on a view, gives each row once, when no row that counts can change it: here when
the newest click, less the `lateness`, has passed the end of its minute.

```console
$ timeout -s INT 2 nq per_minute --config clicks.yaml --follow --final -t ndjson
{"minute":"2026-03-01T10:00:00Z","ids":[1,2,4]}
{"minute":"2026-03-01T10:01:00Z","ids":[3]}
clicks: set aside 1 row late, 1 row ahead of the clock, 1 row seen before
```

The minutes from 10:02 are still open, as a click of them may yet be appended to the file.
[What makes a row final](nq.md#final-rows) says which results have final rows at all.

## The clock

A query reads nothing but its sources, so the time is one:
`now: {package: clock, every: 1s}`. A followed query sees it move; a query that runs once reads
it once. `at` fixes it, for a test:

```console
$ nq recent --config clicks.yaml
[3, 5, 8]
clicks: set aside 1 row late, 1 row ahead of the clock, 1 row seen before
```
