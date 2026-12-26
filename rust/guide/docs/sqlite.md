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
| contains `CHAR`, `CLOB`, `TEXT` | `sqlite.text` |
| contains `BLOB` | `sqlite.blob` |
| contains `REAL`, `FLOA`, `DOUB` | `sqlite.real` |
| `BOOLEAN`, `BOOL` | `bool` |
| `DATE` | `sqlite.date` |
| `DATETIME`, `TIMESTAMP` | `sqlite.datetime`, no time zone |
| `ANY`, or none | `sqlite.any`, which is `dynamic` |
| anything else, `NUMERIC`, `JSON` | `sqlite.numeric`, a decimal |

A value that does not fit its column, such as text in an `INTEGER` column, is an
error value. It fails a query only if the result needs it. A column declared
`JSON` is numeric by these rules, so read it from a `TEXT` column.

## What the database does

NQL asks for only the columns you use, one query per step for all rows, and
pushes filters, sorts, slices and aggregates where SQL means the same as NQL.

```console
$ nq explain 'orders[status = "paid"].id' shop.db
read    orders: SELECT t."id" AS c0, t."status" AS c1 FROM "orders" AS t WHERE (((t."status" COLLATE BINARY = ?1)) OR nql_error_text(t."status")) ORDER BY t."id", t._rowid_
filter  status = "paid"
$ nq explain 'customers.{name, n: count(orders)}' shop.db
read  customers: SELECT t."id" AS c0, t."name" AS c1 FROM "customers" AS t ORDER BY t."id", t._rowid_
read  orders of customers: WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT nq_key, count(*) FROM (SELECT k.ord AS nq_key FROM k JOIN "orders" AS t ON t."customer_id" = k.k0) AS q GROUP BY nq_key
```

Where SQL and NQL would differ (text in a column of numbers, overflow,
collations), NQL does the work itself or reads the rows again to filter them.

## Writing

```console
$ nq 'customers.{name, country}' shop.db -o 'copy.db?table=people'
wrote 6 rows to people in copy.db
$ nq 'count(people)' copy.db
6
```

`table` names the table, `mode` is `create` (default), `append` or `replace`.
See [Output](output.md#databases). Nested values are written as JSON text.

## Not supported

- Only reading and creating tables. No updates or deletes.
- No query parameters of your own: pass values with `--arg`.
- Attached databases and virtual tables are not listed as extras.
