---
title: The nq command
summary: Query a file, a repository or a database from the shell.
order: 2
section: Command line
---

# The nq command

`nq` takes a query and what to run it on: a file, a directory with a git
repository, a database URL or standard input.

```console
$ nq 'it[level::text = "error"].{ts, msg}' app.ndjson
[
  {"ts": "2026-09-28T10:08:10Z", "msg": "store unreadable"},
  {"ts": "2026-09-28T10:53:59Z", "msg": "store unreadable"},
  {"ts": "2026-09-28T11:21:49Z", "msg": "store unreadable"},
  {"ts": "2026-09-28T11:49:42Z", "msg": "store unreadable"}
]
$ nq 'count(it)' sales.parquet
57
```

One unnamed input is `it`, and where it is one object, as a repository or a
database, its fields are names too.

```console
$ nq 'commits[:3].{short, summary, files: count(changes)}' project
[
  {"short": "5172300", "summary": "Fix a slug collision: eight characters", "files": 2},
  {"short": "1a621f4", "summary": "Allow 120 requests a minute", "files": 1},
  {"short": "240f9c2", "summary": "Limit how often a client may ask", "files": 1}
]
$ nq 'customers.{name, orders: count(orders)}' shop.db
[
  {"name": "Ada Byron", "orders": 3},
  {"name": "Bruno Keller", "orders": 2},
  {"name": "Chiara Rossi", "orders": 2},
  {"name": "Dmitri Volkov", "orders": 1},
  {"name": "Élise Martin", "orders": 2},
  {"name": "Farid Haddad", "orders": 0}
]
```

An input's file stem is also its name, and `name=INPUT` gives it another.

```console
$ nq 'sum(sales.units)' sales.csv
559
$ nq 'count(s.customers)' s=shop.db
6
```

## What is there

`nq schema` lists what a query can name. A `→` marks a link, which is read only
where a query names it.

```console
$ nq schema shop.db
it, shop
  customers    → list(customers)
  employees    → list(employees)
  order_items  → list(order_items)
  orders       → list(orders)
  products     → list(products)

customers
  id         integer
  name       text
  country    text
  email      text?
  phone      text?
  joined     date
  orders   → list(orders)

employees
  id                      integer
  name                    text
  title                   text
  manager_id              integer?
  manager               → employees?
  employees_by_manager  → list(employees)

order_items
  order_id      integer
  product_id    integer
  quantity      integer
  order       → orders
  product     → products

orders
  id             integer
  customer_id    integer
  status         text
  placed_at      datetime
  shipped_at     datetime?
  customer     → customers
  order_items  → list(order_items)

products
  id             integer
  name           text
  category       text
  price          numeric(8,2)
  order_items  → list(order_items)
$ nq schema app.ndjson
it, app: list(dynamic)
  fields:
    ts       text
    level    text
    msg      text
    version  text  (in 2 of 42)
    port     int | text  (in 2 of 42)
    path     text  (in 37 of 42)
    status   int  (in 40 of 42)
    ms       int  (in 40 of 42)
    error    {type, file}  (in 4 of 42)
    client   text  (in 3 of 42)
```

## Output

The result is JSON, and what fits in the width is on one line. `-t` chooses
`ndjson`, `csv`, `table` or `raw`.

```console
$ nq 'group(sales, by: {region}, into: {units: sum(units)})' sales.csv -t table
region  units
──────  ─────
north     286
south     273
$ nq 'tags.name' project -t raw
v0.1.0
v0.2.0
v1.0.0
v1.0.1
$ nq 'customers[has_value(email)].{name, email: email!}' shop.db -t csv
name,email
Ada Byron,ada@example.com
Bruno Keller,bruno@example.com
Chiara Rossi,chiara@example.com
Élise Martin,elise@example.com
Farid Haddad,farid@example.com
```

`-o` writes a file, in the format its name says, or a database table.

```console
$ nq 'orders[status = "shipped"]' shop.db -o shipped.parquet
wrote 5 rows to shipped.parquet
$ nq 'count(it)' shipped.parquet
5
```

## Names for your data

An `nq.yaml` in the directory, or one above it, names sources, links between
them and queries. A source is opened only when a query names it.

```yaml
# nq.yaml
sources:
  repo: {package: git, path: project}
  deploys: {path: deploys.json, infer: true}
links:
  repo.tags.deploys: {to: deploys, on: {name: version}}
queries:
  releases: 'repo.tags.{name, summary: commit.summary}'
```

With the `nq.yaml` of the examples:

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
$ nq releases -t table
name    summary                                 live
──────  ──────────────────────────────────────  ────
v0.1.0  Test the slugs                             0
v0.2.0  Add links with a function                  1
v1.0.0  Allow 120 requests a minute                1
v1.0.1  Fix a slug collision: eight characters     0
```

## What a query is asked of a source

`nq explain` shows the plan: a database is asked for the columns and rows the
query needs.

```console
$ nq explain 'orders[status = "paid"].id' shop.db
%0 = scan "it" [the database] : {}
%1 = link %0 "orders" [SELECT t."id" AS c0, t."status" AS c1 FROM "orders" AS t WHERE (((t."status" COLLATE BINARY = ?1)) OR nql_error_text(t."status")) ORDER BY t."id", t._rowid_] : {id: sqlite.integer, customer_id: sqlite.integer, status: sqlite.text, placed_at: sqlite.datetime, shipped_at: sqlite.datetime?} @ (A,)
%2 = field_access %1 "status" : sqlite.text @ (A,)
%3 = literal "paid" : sqlite.text
%4 = lift %3 to %1 zip_depth 0 depth 1 : sqlite.text @ (A,)
%5 = function = (%2, %4) : bool @ (A,)
%6 = filter %1 by %5 : {id: sqlite.integer, customer_id: sqlite.integer, status: sqlite.text, placed_at: sqlite.datetime, shipped_at: sqlite.datetime?} @ (B,)
%7 = field_access %6 "id" : sqlite.integer @ (B,)
```

## Errors

An error says where it is, and what there is instead.

```console
$ nq 'customers.{nme}' shop.db
error: name 'nme' not in scope
names here: name, it, id, country, email, phone, joined, orders, customers, employees, order_items, products, …

1 | customers.{nme}
  |            ^^^
```

At a terminal, `nq repl shop.db` (or `nq` alone) is a prompt that completes
names with Tab.
