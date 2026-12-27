---
title: nq.yaml
summary: Name sources, types, links, queries and sinks.
order: 21
section: The nq command
---

# nq.yaml

`nq` looks for `nq.yaml` in the working directory and above. A source is opened
only when a query names it. This is the examples' file:

```yaml
# nq.yaml
sources:
  repo: {package: git, path: project}
  shop: shop.db
  deploys: {path: deploys.json, infer: true}
  sales: sales.parquet
links:
  repo.tags.deploys: {to: deploys, on: {name: version}}
  repo.commit.deploys: {to: deploys, on: {sha: sha}}
queries:
  releases: 'repo.tags.{name, commit.summary, live: count(deploys[env = "production" and ok])}'
sinks:
  report: {package: parquet, path: out/report.parquet}
```

```console
$ nq 'count(shop.orders)'
10
$ nq 'repo.tags.{name, deploys: deploys.{env, ok}}'
[
  {"name": "v0.1.0", "deploys": [{"env": "staging", "ok": true}]},
  {
    "name": "v0.2.0",
    "deploys": [{"env": "staging", "ok": true}, {"env": "production", "ok": true}]
  },
  {
    "name": "v1.0.0",
    "deploys": [
      {"env": "staging", "ok": true},
      {"env": "production", "ok": false},
      {"env": "production", "ok": true}
    ]
  },
  {"name": "v1.0.1", "deploys": [{"env": "staging", "ok": true}]}
]
```

`--config FILE` names another file. `--no-config` uses none.

## Sources

A source is a location, or the package's options by name. Relative paths start
at the directory of `nq.yaml`.

```yaml
# nq.yaml
sources:
  shop: postgres://localhost/shop
  repo: {package: git, path: .}
  logs: {package: json, path: logs/app.ndjson, type: "struct(level: text, msg: text)"}
```

Without `package`, it follows from the path, as on the command line. An unknown
option is an error:

```console
$ printf 'sources:\n  x: {package: csv, path: sales.csv, delimeter: ";"}\n' > typo.yaml
$ nq 'count(x)' --config typo.yaml
error: typo.yaml:2: sources.x: options: unknown field `delimeter`, expected one of `location`, `path`, `header`, `delimiter`, `types`, `type`
```

## Types

A name for a type, with its parameters. Use it in a cast or in a `type:` option.

```yaml
# nq.yaml
types:
  money: postgres.numeric(10,2)
```

Only primitive types, without `?`, list or struct.

## Links

A link adds a field to records of a source. The key is `record.name`, where the
record is named by a path (`shop.orders`, `repo.tags`) or by its type
(`repo.commit`). `to` is a source or a list in one, and `on` pairs
`own field: field of to`.

```yaml
# nq.yaml
links:
  repo.commit.deploys: {to: deploys, on: {sha: sha}}
  shop.customers.last_deploy: {to: deploys, on: {name: by}, one: true}
```

A link lists every match. `one: true` gives the first, or null. Any two sources
can be linked, whatever their packages.

```console
$ nq 'repo.commits[count(deploys) > 0].{short, envs: deploys.env}'
[
  {"short": "5172300", "envs": ["staging"]},
  {"short": "1a621f4", "envs": ["staging", "production", "production"]},
  {"short": "40f9cdf", "envs": ["staging", "production"]},
  {"short": "b27cae3", "envs": ["staging"]}
]
```

The fields must be of types that can be equal. A link from a number to a text is
an error.

## Queries

A query by name, which can use others.

```yaml
# nq.yaml
queries:
  paid: shop.orders[status = "paid"]
  revenue: sum(paid.order_items.(quantity * product.price))
```

## Sinks

A place to write to, by name, for `-o`:

```yaml
# nq.yaml
sinks:
  report: {package: parquet, path: out/report.parquet}
  summary: {package: sqlite, path: out.db, table: summary, mode: replace}
```

```console
$ nq 'repo.tags.{name}' -o report
wrote 4 rows to out/report.parquet
$ nq 'count(it)' out/report.parquet
4
```

See [Output](output.md#databases) for tables.

## Views and state

`views:` are queries that [`nq run`](views.md) keeps current, each with the place in `to:`, and
`state:` is where they go on from after a restart.

```yaml
# nq.yaml
sources:
  log: {path: live.ndjson, type: "struct(level: text, msg: text)"}
views:
  levels: {query: "group(log, by: {level}).{level, n: count(value)}", to: out/levels.csv, every: 10s}
state: out/state
```

## Facts of a source

Some options say what a source's rows are, whichever package reads it: `event_time`,
`lateness`, `late`, `max_ahead`, `unique`, `idle` and `changes`. See
[Event time](event-time.md).

```yaml
# nq.yaml
sources:
  clicks: {path: clicks.ndjson, type: "struct(user: text, ts: timestamp)", event_time: ts, lateness: 30s}
  now: {package: clock, every: 1s}
```

## Environment variables

`${NAME}` is a variable, and `${NAME:-other}` gives `other` where it is not set.
This is where passwords belong.

```yaml
# nq.yaml
sources:
  shop: postgres://${PGUSER:-nql}:${PGPASSWORD:-secret}@localhost/shop
```

A variable that is not set and has no default is an error:

```console
$ printf 'sources:\n  x: ${SHOP_DB}\n' > env.yaml
$ nq x --config env.yaml
error: env.yaml:2: sources.x: environment variable SHOP_DB is not set
```
