---
title: Kafka
summary: Read and follow topics, and keep a topic with a query's result.
order: 37
section: Sources
---

# Kafka

A topic is a source and a place: `kafka://HOST:PORT/TOPIC`. These examples need a broker, so
the page only shows them. `nq` is built with the `kafka` feature, which is on by default.

```console no-run
$ nq app.ndjson -o kafka://localhost:9092/logs
wrote 42 rows to kafka://localhost:9092/logs
$ nq 'count(it)' kafka://localhost:9092/logs
42
$ nq 'it[level::text = "error"].{ts, msg}' kafka://localhost:9092/logs -t ndjson
{"ts":"2026-09-28T10:08:10Z","msg":"store unreadable"}
...
$ nq --follow 'it[level::text = "error"].msg' kafka://localhost:9092/logs
"store unreadable"
...
```

A topic read once gives every partition from its start to where it ends now, in the order
partition, offset. Followed, it gives new records as they come, the partition that is furthest
behind first. No consumer group is joined: `nq` keeps its own positions.

Records of one partition come in their order; records of several come in no order between them,
once or followed. A list from a followed topic is therefore in the order of arrival, which
another run may not repeat: `sort` by a field where the order matters, and give the source
[event time](event-time.md) where it decides a result.

A record that does not parse is an [error value](optional.md) in its place, which only fails a
query that needs it. `?format=text` reads the text itself.

## Options

| Option | |
| --- | --- |
| `type` | the type of each value, as `"struct(ts: timestamp, level: text)"`; else `dynamic` |
| `format` | `json` (default), `text`, or `debezium`: the table that change events give |
| `from` | `beginning` (default) or `latest` |
| `record` | `true`: rows of `key`, `value`, `partition`, `offset`, `time`, `headers` |
| `key` | for `debezium`, the fields that name a row |
| `config` | more client options, as `security.protocol` |

```console no-run
$ nq 'it[:1]' 'kafka://localhost:9092/logs?record=true&type=struct(ts: timestamp, level: text, msg: text)'
[
  {
    "key": null,
    "value": {"ts": "2026-09-28T10:05:11Z", "level": "info", "msg": "started"},
    "partition": 0,
    "offset": 0,
    "time": "2026-12-26T20:32:28.139Z",
    "headers": []
  }
]
```

```yaml
# nq.yaml
sources:
  log: {package: kafka, brokers: localhost:9092, topic: logs, type: "struct(ts: timestamp, level: text, msg: text)"}
  cdc: {package: kafka, brokers: localhost:9092, topic: shop.public.orders, format: debezium, key: id, type: "struct(id: int, status: text)"}
```

TLS and SASL need a build with the `kafka-ssl` feature.

## Keep a topic current

A [view](views.md) to a topic writes rows that only come as one record each. A result that
changes is an **upsert topic**: one key per row, whose last record is the row, and a tombstone
once the row is gone. `key` names the fields of the record's key, a JSON object. Without it a
result whose rows have their own names, as a group's, is keyed by them: one field's value as it
is (`info`), several as a JSON object.

```yaml
# nq.yaml
sources:
  log: {package: kafka, brokers: localhost:9092, topic: logs, type: "struct(ts: timestamp, level: text, msg: text)"}
views:
  levels:
    query: 'group(log, by: {level}).{level, n: count(value)}'
    to: {package: kafka, brokers: localhost:9092, topic: levels, key: [level]}
state: out/kafka-state
```

```console no-run
$ nq run --once
levels: 3 rows, up to date
levels: wrote 3 rows to kafka://localhost:9092/levels
$ nq more.ndjson -o kafka://localhost:9092/logs
wrote 1 row to kafka://localhost:9092/logs
$ nq run --once
levels: 3 rows, up to date
levels: wrote 1 row to kafka://localhost:9092/levels
$ nq 'it.{key, value}' 'kafka://localhost:9092/levels?record=true' -t ndjson
{"key":"{\"level\":\"info\"}","value":{"level":"info","n":30}}
{"key":"{\"level\":\"error\"}","value":{"level":"error","n":4}}
{"key":"{\"level\":\"warn\"}","value":{"level":"warn","n":8}}
{"key":"{\"level\":\"error\"}","value":{"level":"error","n":5}}
```

Each change and the positions of the sources are one transaction, so a reader that reads only
committed records sees every change once. Each view's positions are in a topic of its own, `nq-positions.` and the view's name. A
second replica of the same `name` (by default `nq.` and the topic) stops the first. `format:
debezium` writes change events, and `format: changes` the lines of a [log](change-logs.md).
