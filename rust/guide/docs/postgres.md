---
title: Postgres
summary: Query a Postgres database in NQL, with filters and aggregates done by it.
order: 34
section: Sources
needs: postgres
---

# Postgres

Here `$SHOP_URL` is a database loaded with the examples' `shop.sql`.

```console
$ nq 'customers.{name, spent: sum(flatten(orders.order_items).(quantity * product.price))}' $SHOP_URL
[
  {"name": "Ada Byron", "spent": 130.85},
  {"name": "Bruno Keller", "spent": 67.50},
  {"name": "Chiara Rossi", "spent": 106.45},
  {"name": "Dmitri Volkov", "spent": 159.00},
  {"name": "Élise Martin", "spent": 104.95},
  {"name": "Farid Haddad", "spent": 0}
]
```

A location is a URL, `postgres://user@host:port/database`. A libpq style string
needs the prefix: `postgres:host=localhost dbname=shop`. Put passwords in
`${PGPASSWORD}` in [`nq.yaml`](config.md#environment-variables).

## Options

| Option | |
| --- | --- |
| `url`, `location` | the database |
| `schema` | which schema; default `public` |
| `table`, `mode` | writing |

```console no-run
$ nq 'count(invoices)' 'postgres://localhost/shop?schema=billing'
```

## Tables and links

Tables, views, materialized views and foreign tables of one schema are fields of
the database. Foreign keys are links in both directions, named as for
[SQLite](sqlite.md#links). A key into another schema has no link.

```console
$ nq 'employees.{name, boss: manager.name, reports: count(employees_by_manager)}' $SHOP_URL -t table
name          boss         reports
────────────  ───────────  ───────
Grace Lee     -                  2
Hugo Brandt   Grace Lee          2
Ines Duarte   Grace Lee          1
Jonas Berg    Hugo Brandt        0
Kemi Adebayo  Hugo Brandt        0
Luca Ferri    Ines Duarte        0
```

## Types

| Postgres | NQL |
| --- | --- |
| `smallint`, `integer`, `bigint` | `postgres.int2`, `int4`, `int8` |
| `numeric`, `numeric(p,s)` | `postgres.numeric`, `postgres.numeric(p,s)` |
| `real`, `double precision` | `postgres.float4`, `float8` |
| `boolean` | `bool` |
| `text`, `varchar(n)`, `char(n)` | `postgres.text`, `varchar(n)`, `char(n)` |
| `bytea` | `postgres.bytea` |
| `date`, `timestamp`, `timestamptz` | `postgres.date`, `timestamp`, `timestamptz` |
| enum | one of its labels, in their order |
| `uuid`, `inet`, `interval`, `time`, others | text of its own type, no order |
| array | `list` of optional elements |
| composite | a struct |
| `json`, `jsonb` | `dynamic` |
| domain | as its base type |

```console
$ nq schema $SHOP_URL
...
  customers    → list(customers)
  employees    → list(employees)
  order_items  → list(order_items)
  orders       → list(orders)
  products     → list(products)

customers
  id         int4
  name       text
  country    text
  email      text?
  phone      text?
  joined     date
  orders   → list(orders)

employees
  id                      int4
  name                    text
  title                   text
  manager_id              int4?
  manager               → employees?
  employees_by_manager  → list(employees)

order_items
  order_id      int4
  product_id    int4
  quantity      int4
  order       → orders
  product     → products

orders
  id             int4
  customer_id    int4
  status         text
  placed_at      timestamp
  shipped_at     timestamp?
  customer     → customers
  order_items  → list(order_items)

products
  id             int4
  name           text
  category       text
  price          numeric(8,2)
  order_items  → list(order_items)
$ nq --no-config --type 'sum(products.price)' $SHOP_URL
numeric
$ nq 'orders[status = "shiped"].id' $SHOP_URL
[]
```

The last is not an error: `status` is a text with a `CHECK`, not an enum.

## What the database does

NQL asks for only the columns you use, one query per step for all rows. Pushed:
comparisons on integers, texts and bools (`and`, `or` too), `contains`,
`starts_with`, slices, `count`, `sum`, `min`, `max`, `avg` of integers, and a
sort by integer or text columns. After a filter on a numeric, a date or a
timestamp, NQL filters the rows again, so the `count` or slice that follows runs
in `nq`. `avg` of a numeric, `group`, other sorts, a filter through a link and
other functions run in `nq`; `nq explain` shows which.

```console
$ nq explain 'orders[status = "paid"].{id, who: customer.name}' $SHOP_URL
read  orders: SELECT t."id" AS c0, t."customer_id" AS c1 FROM "public"."orders" AS t WHERE (t."status" = $1::text::text) ORDER BY t."id"
read  customer of orders: SELECT k.ord - 1 AS nq_key, t."name" AS c0 FROM unnest($1::text[]::int8[]) WITH ORDINALITY AS k(k0, ord) JOIN "public"."customers" AS t ON t."id" = k.k0 ORDER BY k.ord, t."id"
$ nq explain 'count(orders[placed_at >= "2025-03-01"])' $SHOP_URL
read       orders: SELECT t."placed_at" AS c0 FROM "public"."orders" AS t WHERE ((t."placed_at" >= $1::text::timestamp) OR NOT isfinite(t."placed_at")) ORDER BY t."id"
filter     placed_at >= "2025-03-01"
aggregate  count(orders[placed_at >= "2025-03-01"])
```

`nq explain --full` shows the plan with every type. All the reads of a query see
one snapshot.

Text is compared by code point (`COLLATE "C"`), not by the column's collation,
so an index in another collation is not used.

## Writing

```console
$ nq 'customers.{name, country}' shop.db -o "$SHOP_URL?table=people"
wrote 6 rows to public.people
$ nq 'count(people)' $SHOP_URL
6
```

Nested values become `jsonb`. Enums and types only one database knows are written
as `text`, and arrays as `jsonb`. `mode` is `create` (default), `append` or
`replace`, and a result is written in one transaction.

## Follow a database

With `--follow`, a query is kept current as rows are inserted, updated and deleted. `nq` reads
the changes from a logical replication slot, so the server needs `wal_level = logical`, and
the user needs to be allowed to replicate. A table is told apart by its primary key.

```console
$ (sleep 1; psql "$SHOP_URL" -qc "update orders set status = 'shipped' where id = 108") & timeout -s INT 4 nq --follow 'count(orders[status = "new"])' $SHOP_URL -t changes | nq it changes:-
1
```

The count went down by one while `nq` followed, and the second `nq` reads what was written to
the end. `nq` makes a publication `nql` for the tables it follows, and a slot that goes with the
process.

To stop and go on, the slot has to stay. A [view](views.md#stopping-and-starting-again) with a
state has its own, named after the source and the view, as `nq_shop_orders`; with `?slot=NAME`
on the source it is `NAME` and the view (`nq_NAME_orders`), and `--follow --state` counts as the
view `follow`. A slot that stays holds back the server's log while nothing reads it, so drop one
you no longer use: `select pg_drop_replication_slot('NAME')`. `nq status` and `nq run` name the
ones that no view of `nq.yaml` reads.

## Keep a table current

A view whose `to:` is a table of a database is written row by row. Its primary key is what names
a row where the query carries that through (a primary key, a group's key), else a column `nq_id`
of `nq`'s own beside any `key:`. The positions of the sources are written in the same
transaction, into `nq_positions`. A field that holds a list is a JSON column.

```console
$ printf 'sources:\n  shop: {package: postgres, url: "${SHOP_URL}"}\nviews:\n  per_status: {query: "group(shop.orders, by: {status}).{status, n: count(value)}", to: {package: postgres, url: "${SHOP_URL}", table: per_status, key: [status]}}\n' > keep.yaml
$ nq run --once --config keep.yaml
per_status: 4 rows, up to date
per_status: wrote 4 rows to public.per_status
$ psql "$SHOP_URL" -c 'select status, n from per_status order by status'
  status   | n
-----------+---
 cancelled | 1
 new       | 1
 paid      | 2
 shipped   | 6
(4 rows)
```

## Not supported

- No TLS yet: `sslmode=require` fails. Use a local server or a tunnel.
- One schema per source. Name each with `?schema=` to use two.
- No updates or deletes, and no functions of Postgres.
