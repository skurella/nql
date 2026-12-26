---
title: From tables to a nested report
summary: A SQLite shop, links instead of joins, a nested report, the SQL behind it, and the same on Postgres.
order: 3
---

# From tables to a nested report

`shop.sql` in [`rust/examples/`](../../examples) makes a small shop: customers, orders, order
lines, products and employees.

```console no-run
$ sqlite3 shop.db < shop.sql
```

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

The foreign keys became links. `orders.customer` goes to one row, `customers.orders` to many.

## Look around

```console
$ nq 'customers.{name, country}' shop.db -t table
name           country
─────────────  ───────
Ada Byron      GB
Bruno Keller   DE
Chiara Rossi   IT
Dmitri Volkov  DE
Élise Martin   FR
Farid Haddad   FR
$ nq 'products[price > 10].{name, price}' shop.db
[
  {"name": "Espresso beans 1kg", "price": 18.50},
  {"name": "Filter beans 1kg", "price": 16.00},
  {"name": "Moka pot", "price": 32.00},
  {"name": "Hand grinder", "price": 79.00}
]
```

This is `SELECT name, price FROM products WHERE price > 10`. The filter goes on the left and
the fields on the right.

## Links instead of joins

```console
$ nq 'orders[customer.country = "DE"].{id, who: customer.name, status}' shop.db
[
  {"id": 102, "who": "Bruno Keller", "status": "shipped"},
  {"id": 106, "who": "Bruno Keller", "status": "paid"},
  {"id": 107, "who": "Dmitri Volkov", "status": "paid"}
]
```

`customer.name` follows the link. In SQL it is a join on `customer_id`. The other way round
gives a list:

```console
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

Farid has 0 orders and is still there. A SQL inner join would drop Farid, and `count(*)` over a
left join would say 1.

## A nested report

For each customer, the orders, their lines and the total:

```console
$ nq 'customers[country = "DE"].{name, orders: orders.{id, status, lines: order_items.{product: product.name, quantity}, total: sum(order_items.(quantity * product.price))}}' shop.db
[
  {
    "name": "Bruno Keller",
    "orders": [
      {
        "id": 102,
        "status": "shipped",
        "lines": [
          {"product": "Filter beans 1kg", "quantity": 1},
          {"product": "Moka pot", "quantity": 1}
        ],
        "total": 48.00
      },
      {
        "id": 106,
        "status": "paid",
        "lines": [{"product": "Decaf beans 500g", "quantity": 2}],
        "total": 19.50
      }
    ]
  },
  {
    "name": "Dmitri Volkov",
    "orders": [
      {
        "id": 107,
        "status": "paid",
        "lines": [
          {"product": "Filter beans 1kg", "quantity": 5},
          {"product": "Hand grinder", "quantity": 1}
        ],
        "total": 159.00
      }
    ]
  }
]
```

In SQL this is three queries and code to stitch them, or JSON aggregation. Here the shape of
the query is the shape of the result.

`quantity * product.price` is inside `.(…)` because it is computed for each line. A total per
customer crosses two list levels, so it needs [`flatten`](../docs/aggregates.md#flatten):

```console
$ nq 'sort(customers.{name, spent: sum(flatten(orders.order_items.(quantity * product.price)))}, by: desc(spent))' shop.db -t table
name            spent
─────────────  ──────
Dmitri Volkov  159.00
Ada Byron      130.85
Chiara Rossi   106.45
Élise Martin   104.95
Bruno Keller    67.50
Farid Haddad        0
```

A table-shaped report groups instead:

```console
$ nq 'group(order_items, by: {product.category}, into: {units: sum(quantity), revenue: sum(it.(quantity * product.price))})' shop.db -t table
category   units  revenue
─────────  ─────  ───────
coffee        15   236.25
equipment      9   271.00
tea           10    61.50
```

## The SQL

`nq explain` shows what the database is asked for. It runs nothing.

```console
$ nq explain 'orders[status = "paid"].{id, who: customer.name}' shop.db
read    orders: SELECT t."id" AS c0, t."customer_id" AS c1, t."status" AS c2 FROM "orders" AS t WHERE ((t."status" COLLATE BINARY = ?1) OR nql_error_text(t."status")) ORDER BY t."id", t._rowid_
filter  status = "paid"
read    customer of orders: WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT k.ord AS nq_key, t."name" AS c0 FROM k JOIN "customers" AS t ON t."id" = k.k0 ORDER BY k.ord, t."id", t._rowid_
```

A `read` line is a query sent to the database. The filter is in its `WHERE`, only the columns
the query uses are selected, and the customers are read in one query for all the rows, not
one per order. The other lines are work done in `nq`; here the filter is checked again.
`--full` prints the whole plan.

Not every step is sent to the database. A `group`, an `avg` and most sorts run in `nq`,
and so does a `[:3]` after them. Read `explain` when a table is large.

## Write the result back

```console
$ nq 'customers.{name, spent: sum(flatten(orders.order_items.(quantity * product.price)))}' shop.db -o 'shop.db?table=spending'
wrote 6 rows to spending in shop.db
$ nq 'spending[spent > 100]' shop.db
[
  {"name": "Ada Byron", "spent": 130.85},
  {"name": "Chiara Rossi", "spent": 106.45},
  {"name": "Dmitri Volkov", "spent": 159},
  {"name": "Élise Martin", "spent": 104.95}
]
```

## The same on Postgres

The queries do not change, only the input. Load the data, then point `nq` at the URL:

```console no-run
$ createdb shop
$ psql -d shop -f shop.sql
$ nq 'customers.{name, orders: count(orders)}' postgres://localhost/shop -t table
name           orders
─────────────  ──────
Ada Byron           3
Bruno Keller        2
Chiara Rossi        2
Dmitri Volkov       1
Élise Martin        2
Farid Haddad        0
$ nq explain 'orders[status = "paid"].id' postgres://localhost/shop
```

The types are Postgres's, such as `int4` and `numeric(8,2)`, and `explain` shows Postgres
SQL. A password belongs in `${NAME}` in [`nq.yaml`](../docs/config.md), not on the command
line.

## Next

- [The SQLite package](../docs/sqlite.md) and [the Postgres package](../docs/postgres.md).
- [Aggregates and group](../docs/aggregates.md).
- [Join a repository, a database and a file](across.md).
