---
title: The nq command
summary: Query a file, a repository or a database from the shell.
order: 20
section: The nq command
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

```text
nq QUERY [INPUT…] [-o OUTPUT]   run a query
nq schema [INPUT…]              what there is to query
nq explain QUERY [INPUT…]       the plan, with what each source is asked
nq packages [NAME]              the packages, their options and types
nq functions [NAME]             the functions, each with an example
nq repl [INPUT…]                a prompt (also `nq` alone)
nq serve [INPUT…]               answer queries from psql and HTTP
nq LOCATION                     show a file, or what a database holds
```

A location alone is shown: a file by its content, a database, repository or directory by
its schema.

```console
$ nq orders.json
...
$ nq shop.db
it, shop
  customers    → list(customers)
  ...
```

## Inputs

| An input is | such as |
| --- | --- |
| a file | `sales.csv`, `app.ndjson`, `shop.db` |
| files by a glob, or a directory of them | `'logs/*.ndjson'`, `json:logs`, `csv:data`, `parquet:parts` |
| standard input | `-` |
| a directory | a git repository (`.`), or `fs:DIR` for its files |
| a database's URL | `postgres://localhost/shop`, `sqlite:FILE` |

Quote a glob, so that `nq` and not the shell expands it. All the files it
matches are one input, unless a file has that very name.

```console
$ mkdir logs && cp app.ndjson logs/a.ndjson && cp app.ndjson logs/b.ndjson
$ nq 'count(it)' 'logs/*.ndjson'
84
$ nq 'count(it)' json:logs
84
```

There is no reading over `http`. Download first and pipe it in:

```console no-run
$ curl -s https://example.com/issues.json | nq --no-config 'count(it)'
```

One unnamed input is `it`. Where it is one object, as a repository or a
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

An input's file stem is also its name, and `name=INPUT` gives it another. With
several inputs, each goes by its name.

```console
$ nq 'sum(sales.units)' sales.csv
559
$ nq 'count(s.customers) + count(p.commits)' s=shop.db p=project
19
```

A stem never takes the place of a field. In `orders.json`, `orders` is the
field, and the whole document is `it`:

```console
$ nq 'orders.id' orders.json
["A-1", "A-2", "A-3", "A-4"]
```

`-` is standard input. Without an `nq.yaml`, piped input is `it` and its fields are names.
With one, write `it`, or pass `-`:

```console
$ echo '{"name": "Ada"}' | nq --no-config 'name'
"Ada"
$ cat sales.csv | nq 'count(it)' csv:-
57
```

`nq` finds the package from the URL scheme, the extension or what is in a
directory. `package:location` says it: `json:notes.txt`, `git:.`, `fs:project`.
Options of the package go after the location, or with `-O`:

```console
$ nq 'it[0]' 'sales.csv?types=text'
{
  "date": "2025-01-09",
  "region": "north",
  "product": "Green tea 100g",
  "units": "15",
  "revenue": "96.00"
}
$ nq 'it[0].units' sales.csv -O types=text
"15"
```

`nq packages NAME` lists the options.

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

A JSON file is [dynamic](json.md): `schema` shows what is in it, and a query
casts what it computes with.

`--type` prints the type of a query's result without running it:

```console
$ nq --type 'customers.{name, n: count(orders)}' shop.db
list({name: text, n: int})
```

## Values from the shell

`--arg name=text` binds a text, `--json-arg name=JSON` any JSON value. They are
names in the query, so nothing needs quoting inside it.

```console
$ nq 'customers[country = c].name' shop.db --arg c=DE
["Bruno Keller", "Dmitri Volkov"]
$ nq 'commits[:n].short' project --json-arg n=2
["5172300", "1a621f4"]
```

`-f FILE` reads the query from a file.

## Names for your data

An [`nq.yaml`](config.md) in the directory, or one above it, names sources,
links between them and queries. With the one in the examples:

```console
$ nq releases -t table
name    summary                                 live
──────  ──────────────────────────────────────  ────
v0.1.0  Test the slugs                             0
v0.2.0  Add links with a function                  1
v1.0.0  Allow 120 requests a minute                1
v1.0.1  Fix a slug collision: eight characters     0
```

## Facts of a source, and the time

Beside its package's own options, any source can be told these, in `nq.yaml` or with `-O`:

```yaml
sources:
  clicks:
    path: clicks.ndjson
    package: json
    type: "struct(id: int, ts: timestamp, user: text)"
    event_time: ts      # a date or timestamp that is never null
    lateness: 30s       # a row this far behind its partition is not part of the source
    late: late.ndjson   # a file the rows set aside for their time are appended to
    max_ahead: 1h       # a row further ahead of the clock is set aside too
    idle: 1m            # a partition quiet this long stops holding the watermark back
    unique: id          # a copy of a row, by its id, is left out
  countries:
    path: countries.csv
    changes: false      # read once
  now: {package: clock, every: 1s}
```

A source that names an `event_time` says every row has one, so a row without a readable one is
set aside. A row is late by what its own partition held before it, so a single run and a followed one keep
the same rows. `lateness`, `max_ahead` and `unique` need rows that only come, in an order, as
the lines of a file do; a database's tables do not. What is set aside is counted on standard
error: `clicks: set aside 2 rows late, 1 row seen before`.

The clock is a source like any other. `nq --follow 'orders[ts > add_seconds(now, -3600)]'`
drops an order when it is an hour old.

## Final rows

`--follow --final`, or `final: true` on a view, gives each row of the result once,
when nothing that can still come would change it, and then keeps nothing for it.
The rows are in the order they became final, not the query's, and the result only
grows, so NDJSON files and plain Kafka topics take it.

```sh
nq 'group(it, by: {minute: truncate(ts, "minute")}).{minute, n: count(value)}' \
    orders.ndjson -O event_time=ts -O lateness=10s -O 'type=struct(ts: timestamp)' \
    --follow --final
```

A row is final when the watermarks pass the end of what it covers: the window a
group's key names (`truncate(ts, …)`, `date(ts)`, `windows(ts, …)` flattened), a
session's last time plus its gap (`flatten` of `sessions(…)` per group), or
the latest time a matched row can have, where its event time is bounded against
the row's (`ts < add_seconds(t, 3600)`). Without a lower bound (`ts >= t`) the
matched rows are kept for ever, though the result is final. The end of a pipe or
of a file that ends closes everything; stopping does not, and neither does
`nq run --once`. A query no row of which would ever be final is refused before
anything is read, with the expression to blame; `nq explain --follow` says when a
row is final and what is kept until then.

With a `state:` (or `--state`), a restart gives no row a second time and loses
none. The place must then be one that holds positions, as a file of lines.

## What a source is asked

`nq explain` shows what each source is asked, a database in SQL, and what is
left to do in memory. `--full` shows the whole plan, with every type.

```console
$ nq explain 'orders[status = "paid"].{id, total: sum(order_items.(quantity * product.price))}' shop.db
read       orders: SELECT t."id" AS c0, t."status" AS c1 FROM "orders" AS t WHERE ((t."status" COLLATE BINARY = ?1) OR nql_error_text(t."status")) ORDER BY t."id", t._rowid_
filter     status = "paid"
read       order_items of orders: WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT k.ord AS nq_key, t."product_id" AS c0, t."quantity" AS c1 FROM k JOIN "order_items" AS t ON t."order_id" = k.k0 ORDER BY k.ord, t."order_id", t."product_id", t._rowid_
read       product of order_items: WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT k.ord AS nq_key, t."price" AS c0 FROM k JOIN "products" AS t ON t."id" = k.k0 ORDER BY k.ord, t."id", t._rowid_
compute    quantity * product.price
aggregate  sum(order_items.(quantity * product.price))
```

`--time` says where the time went.

## Errors

An error says where it is, and what there is instead.

```console
$ nq 'customers.{nme}' shop.db
error: name 'nme' not in scope
names here: name, it, id, country, email, phone, joined, orders, customers, employees, order_items, products, …

1 | customers.{nme}
  |            ^^^
```

| Exit code | Meaning |
| --- | --- |
| 0 | done |
| 1 | a source or a sink failed |
| 2 | the query is wrong |
| 3 | the query failed while running |

## At a prompt

`nq repl shop.db` (or `nq` alone, at a terminal) is a prompt that completes names
with Tab.

Results are [written](output.md) as JSON, or as `-t` and `-o` say. To query from
`psql` or a program, see [serving](serve.md).
