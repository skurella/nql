---
title: Join a repository, a database and a file
summary: Query git, SQLite and files in one query, with links in nq.yaml, and write the result to Parquet.
order: 4
---

# Join a repository, a database and a file

One query can read several sources. The examples use the repository `project`, the database
`shop.db`, and the files `deploys.json` and `sales.csv` in
[`rust/examples/`](../../examples).

## Without a configuration

Give each input a name with `name=`. `--no-config` ignores the `nq.yaml` in the directory.

```console
$ nq --no-config 'repo.tags.(t => {name: t.name, envs: deploys[version = t.name].env})' repo=project 'deploys=deploys.json?infer=true'
[
  {"name": "v0.1.0", "envs": ["staging"]},
  {"name": "v0.2.0", "envs": ["staging", "production"]},
  {"name": "v1.0.0", "envs": ["staging", "production", "production"]},
  {"name": "v1.0.1", "envs": ["staging"]}
]
```

The filter is the join: for each tag, the deploys with that version. `t =>` names the tag,
since both have fields that could be confused. `?infer=true` gives the JSON rows a type, so
`version` compares with a text. Quote it, or the shell reads `?`.

A database and a CSV file:

```console
$ nq --no-config 'shop.products.{name, in_csv: sum(sales[product = name].units), ordered: sum(order_items.quantity)}' shop=shop.db sales=sales.csv -t table
name                in_csv  ordered
──────────────────  ──────  ───────
Espresso beans 1kg     133        6
Filter beans 1kg        83        6
Decaf beans 500g         0        3
Green tea 100g         115        5
Earl Grey 100g           0        5
Moka pot                82        3
Hand grinder           146        2
Paper filters            0        4
```

`name` in `sales[product = name]` is the product's, because sales rows have no `name`.

## With nq.yaml

Writing the join once is better. `nq.yaml` names the sources and links them:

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
  releases: 'repo.tags.{name, summary: commit.summary, live: count(deploys[env = "production" and ok])}'
sinks:
  report: {package: parquet, path: out/report.parquet}
```

This file is in the examples directory, so the next queries need no inputs. A source is
opened only when a query names it.

```console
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
$ nq 'repo.commits[count(deploys) > 0].{short, author: author.name, env: deploys.env}'
[
  {"short": "5172300", "author": "Maya Chen", "env": ["staging"]},
  {"short": "1a621f4", "author": "Tom Okafor", "env": ["staging", "production", "production"]},
  {"short": "40f9cdf", "author": "Maya Chen", "env": ["staging", "production"]},
  {"short": "b27cae3", "author": "Tom Okafor", "env": ["staging"]}
]
$ nq 'count(sales[product = "Moka pot"])'
9
```

`repo.tags.deploys` reads like a field. A link from the configuration matches on the fields
in `on:`, and a tag with no deploy has an empty list.

A named query is used by its name:

```console
$ nq releases -t table
name    summary                                 live
──────  ──────────────────────────────────────  ────
v0.1.0  Test the slugs                             0
v0.2.0  Add links with a function                  1
v1.0.0  Allow 120 requests a minute                1
v1.0.1  Fix a slug collision: eight characters     0
$ nq 'releases[live = 0].name'
["v0.1.0", "v1.0.1"]
```

## Write Parquet, read it back

`-o` takes a file or a sink of the configuration:

```console
$ nq releases -o releases.parquet
wrote 4 rows to releases.parquet
$ nq 'it[live > 0]' releases.parquet
[
  {"name": "v0.2.0", "summary": "Add links with a function", "live": 1},
  {"name": "v1.0.0", "summary": "Allow 120 requests a minute", "live": 1}
]
$ nq releases -o report
wrote 4 rows to out/report.parquet
$ nq 'count(it)' out/report.parquet
4
```

Parquet keeps the types, nested ones included. CSV would refuse a list in a cell.

With piped input, name standard input with `-`. In a directory with an `nq.yaml` it is not
`it` by itself:

```console
$ echo '{"tag": "v1.0.0"}' | nq 'repo.tags[name = tag::text].commit.summary' -
["Allow 120 requests a minute"]
```

## Next

- [nq.yaml](../docs/config.md): sources, links, queries, sinks and passwords.
- [Output](../docs/output.md): formats and writing to databases.
- [Embed nq in a service](embed.md).
