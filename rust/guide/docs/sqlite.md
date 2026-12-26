---
title: SQLite
summary: Query a database file; foreign keys become links.
order: 33
section: Sources
---

# SQLite

```console
$ nq 'customers.{name, spent: sum(flatten(orders.order_items).(quantity * product.price))}' shop.db
[
  {"name": "Ada Byron", "spent": 130.85},
  {"name": "Bruno Keller", "spent": 67.50},
  {"name": "Chiara Rossi", "spent": 106.45},
  {"name": "Dmitri Volkov", "spent": 159.00},
  {"name": "Élise Martin", "spent": 104.95},
  {"name": "Farid Haddad", "spent": 0}
]
```

`.sqlite`, `.sqlite3` and `.db` files, or `sqlite:FILE` for any other name. The
database is one object, and each table and view is a field of it.

## Links

Foreign keys are links, in both directions.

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
```

| Foreign key | Link |
| --- | --- |
| `orders.customer_id` to `customers` | `orders.customer`, and `customers.orders` |
| a key to its own table, `employees.manager_id` | `employees.manager`, and `employees.employees_by_manager` |
| two keys to one table | `…_by_` and the column: `users.messages_by_sender` |

The name of a to-one link is the column without `_id`. For a relation that the
database does not declare, add a [link](config.md#links).

## Types

The declared type of a column decides, as SQLite itself lets a column hold
anything.

| Declared | NQL |
| --- | --- |
| contains `INT` | `sqlite.integer` |
| contains `CHAR`, `CLOB`, `TEXT`; `STRING`, `UUID`, `ENUM` | `sqlite.text` |
| contains `BLOB` | `sqlite.blob` |
| contains `REAL`, `FLOA`, `DOUB` | `sqlite.real` |
| `NUMERIC`, `DECIMAL`, `NUMBER` | `sqlite.numeric`, a decimal; `numeric(10,2)` keeps its scale |
| `BOOLEAN`, `BOOL` | `bool` |
| `DATE` | `sqlite.date` |
| `DATETIME`, `TIMESTAMP` | `sqlite.datetime`, no time zone |
| `TIME` | `sqlite.time`, text |
| `JSON`, `JSONB` | `dynamic` |
| anything else, or none | `sqlite.any`, which is `dynamic` |

A value that does not fit its column, such as text in an `INTEGER` column, is an
error value. It fails a query only if the result needs it.

## What the database does

NQL asks for only the columns you use, one query per step for all rows. Pushed:
comparisons, `contains`, `starts_with`, slices, `count`, `sum` of integers, `min`,
`max`, and a sort by integer columns. After a filter on text, a decimal or a
time, NQL filters the rows again, so the `count` or slice that follows runs in
`nq`. `avg`, `group`, a filter through a link and other functions run in `nq`;
`nq explain` shows which.

```console
$ nq explain 'orders[status = "paid"].id' shop.db
read    orders: SELECT t."id" AS c0, t."status" AS c1 FROM "orders" AS t WHERE ((t."status" COLLATE BINARY = ?1) OR nql_error_text(t."status")) ORDER BY t."id", t._rowid_
filter  status = "paid"
$ nq explain 'customers.{name, n: count(orders)}' shop.db
read  customers: SELECT t."id" AS c0, t."name" AS c1 FROM "customers" AS t ORDER BY t."id", t._rowid_
read  orders of customers: WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT nq_key, count(*) FROM (SELECT k.ord AS nq_key FROM k JOIN "orders" AS t ON t."customer_id" = k.k0) AS q GROUP BY nq_key
```

## Writing

```console
$ nq 'customers.{name, country}' shop.db -o 'copy.db?table=people'
wrote 6 rows to people in copy.db
$ nq 'count(people)' copy.db
6
```

`table` names the table, `mode` is `create` (default), `append` or `replace`.
See [Output](output.md#databases). Nested values are written as JSON text.

## Keep a table current

A [view](views.md) can keep a table of a database file, row by row. A database file is not
[followed](following.md#what-can-be-followed) itself: the view's query reads something that
changes, such as a log.

```console
$ head -6 app.ndjson > live.ndjson
$ nq run levels --once --config live.yaml
levels: 2 rows, up to date
levels: wrote 2 rows to levels of out/log.db
$ nq 'it.levels.{level, n}' out/log.db
[{"level": "error", "n": 1}, {"level": "info", "n": 5}]
```

The view is `{to: {package: sqlite, path: out/log.db, table: levels, key: [level]}}` in the
examples' `live.yaml`. `key` names unique columns. The table's primary key is what names a row of
the result, here the group's `level`; a result whose rows have no such names gets a column
`nq_id`. `nq` writes only into a table it made, unless `replace: true`.

## Not supported

- Only reading and creating tables. No updates or deletes.
- No query parameters of your own: pass values with `--arg`.
- Attached databases are not listed. A virtual table is listed as a table.
