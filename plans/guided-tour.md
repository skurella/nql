# Guided language tour: plan

The tour becomes one story in three acts. Status: story approved by the
owner. SQL sits behind a tab beside NQL (owner: "I don't want this centered
around SQL - I just want it to be available"), so the parts are named for
NQL's ideas. Built on branch `guided-tour`, which now differs in detail from
the tables below. The SQL is PostgreSQL, checked by a test in PGlite.

Each step adds one idea and shows one query, two at most. Every NQL query
below runs on the sample catalog at ca9b04b, except where noted.

## Act 1: You already know this (SQL beside every query)

| Idea | NQL | SQL |
| --- | --- | --- |
| A query is a value | `42` | `SELECT 42` |
| Struct | `{price: 79.0, qty: 2, total: price * qty}` | `SELECT price, qty, price * qty AS total FROM (SELECT 79.0 AS price, 2 AS qty) t` |
| List | `[36, 38, 40]` | `VALUES (36), (38), (40)` |
| Values nest | `{sizes: [36, 38, 40], biggest: max(sizes)}` | `SELECT array_agg(size), max(size) FROM (VALUES (36), (38), (40)) t(size)` |
| A table is a list of structs | `customers` | `SELECT * FROM customers` (flat columns only: the hinge to act 2) |
| Pick columns | `customers.{name, country}` | `SELECT name, country FROM customers` |
| Pick rows | `customers[country = "NL"].{name, country}` | `SELECT name, country FROM customers WHERE country = 'NL'` |
| Group | `group(customers, by: {country}, into: {n: count(it)})` | `SELECT country, count(*) AS n FROM customers GROUP BY country` |

## Act 2: Where SQL starts to struggle

One question, in stages: what is each customer worth?

1. `customers.orders.status`: a path needs no join.
2. `customers.{name, orders: count(orders)}`: SQL needs a join and GROUP BY.
3. `customers.{name, spent: sum(flatten(orders.items).(price * quantity))}`: introduces `flatten`.
4. The same plus `shipping: sum(flatten(orders.shipments).cost)`: the payoff.
   One more SQL join gives wrong totals. Measured in DuckDB: Alice's
   shipping 15.0 instead of 10.0, Carol's spending 316.0 instead of 158.0.

## Act 3: The rest of the language (no SQL)

Projection to any value, binders (`customers.{c => name, lines:
orders.items.{customer: c.name, name, quantity}}` only, no alias example),
the pipe, `single`, optional values.

Leaves the tour: `{a: 7 / 2, b: 7 // 2, c: 7 % 2}` and some extra filter and
optional-value examples.

## Notes

- SQL runs against flat tables: customers(id, name, email, country, phone),
  orders(id, customer_id, created, status), items(order_id, name, quantity,
  price, discount), shipments(order_id, carrier, cost). The catalog's orders
  have no id; the flat tables need one.
- "Every query on the site is checked" (web/AGENTS.md) should hold for the SQL too.
