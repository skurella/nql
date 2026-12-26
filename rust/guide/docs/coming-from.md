---
title: From SQL and jq
summary: What you know from SQL or jq, and how NQL says it.
order: 2
section: Start here
---

# From SQL and jq

The examples run on the shop of the [examples](start.md) and on small JSON files.

## From SQL

| SQL | NQL |
| --- | --- |
| `SELECT name, price FROM products` | `products.{name, price}` |
| `WHERE price > 10` | `products[price > 10]` |
| `WHERE country IN ('GB', 'IT')` | `customers[any(["GB", "IT"] = country)]` |
| `ORDER BY price DESC LIMIT 3` | `sort(products, by: desc(price))[:3]` |
| `LIMIT 2 OFFSET 2` | `sort(customers, by: name)[2:4]` |
| `GROUP BY customer_id` | `group(orders, by: {customer_id}, into: {n: count(it)})` |
| `HAVING count(*) > 1` | a filter after the group |
| `count(DISTINCT customer_id)` | `count(distinct(orders.customer_id))` |
| `LEFT JOIN orders` | a link: `customers.{name, orders}` |
| `IS NULL`, `COALESCE(a, b)` | `not has_value(a)`, `a ?? b` |
| `CASE` | a lookup, or `??` |

```console
$ nq 'products[price > 10].{name, price}' shop.db -t table
name                price
──────────────────  ─────
Espresso beans 1kg  18.50
Filter beans 1kg    16.00
Moka pot            32.00
Hand grinder        79.00
$ nq 'customers[any(["GB", "IT"] = country)].name' shop.db
["Ada Byron", "Chiara Rossi"]
$ nq 'sort(products, by: desc(price))[:3].name' shop.db
["Hand grinder", "Moka pot", "Espresso beans 1kg"]
$ nq 'sort(customers, by: name)[2:4].name' shop.db
["Chiara Rossi", "Dmitri Volkov"]
$ nq 'group(orders, by: {customer_id}, into: {n: count(it)})[n > 1]' shop.db -t table
customer_id  n
───────────  ─
          1  3
          2  2
          3  2
          5  2
$ nq 'count(distinct(orders.customer_id))' shop.db
5
```

A join is a step through a link, and it keeps every row on the left. A customer
without orders has an empty list:

```console
$ nq 'customers.{name, shipped: orders[status = "shipped"].id}' shop.db
[
  {"name": "Ada Byron", "shipped": [101, 103]},
  {"name": "Bruno Keller", "shipped": [102]},
  {"name": "Chiara Rossi", "shipped": []},
  {"name": "Dmitri Volkov", "shipped": []},
  {"name": "Élise Martin", "shipped": [105, 109]},
  {"name": "Farid Haddad", "shipped": []}
]
```

Where there is no link, filter the other list by the field, and name the outer
element with `c =>` if both have fields of that name:

```console
$ nq 'products.(p => {p.name, ordered: sum(order_items[product_id = p.id].quantity)})' shop.db -t table
name                ordered
──────────────────  ───────
Espresso beans 1kg        6
Filter beans 1kg          6
Decaf beans 500g          3
Green tea 100g            5
Earl Grey 100g            5
Moka pot                  3
Hand grinder              2
Paper filters             4
```

```console
$ nq 'customers[not has_value(email)].name' shop.db
["Dmitri Volkov"]
$ nq 'customers.(phone ?? "(none)")' shop.db
["+44 20 7946 0001", "(none)", "+39 06 5550 0102", "(none)", "+33 1 55 50 01 03", "(none)"]
```

There is no `CASE` and no `if`. A default is `??`. Several branches are a lookup
in a list of your own, given with `--json-arg` or as a source:

```console
$ nq 'orders[6:9].(o => {o.id, state: states[status = o.status][0].label ?? "other"})' shop.db --json-arg states='[{"status": "shipped", "label": "done"}, {"status": "paid", "label": "open"}]'
[{"id": 107, "state": "open"}, {"id": 108, "state": "other"}, {"id": 109, "state": "done"}]
```

A slice or a filter after `.{…}` applies to each struct, not to the list. Put
the list in parentheses: `(products.{name, price})[:3]`.

## From jq

| jq | NQL |
| --- | --- |
| `.scripts.test` | `scripts.test` |
| `.orders[].id` | `orders.id` |
| `.[] \| select(.ok)` | `it[ok]` |
| `map(.sku)` | `items.sku`, or `items.(e)` for an expression |
| `add` | `sum(x)` |
| `length` | `count(x)`, or `length(s)` of a text |
| `keys` | `entries(x).key`, in the file's order, not sorted |
| `to_entries` | `entries(x)` |
| `group_by(.region)` | `group(x, by: {region})` |
| `unique`, `sort_by(.n)` | `distinct(x)`, `sort(x, by: n)` |
| `.a // "none"` | `a ?? "none"` |
| `{id, n: .name}` | `.{id, n: name}` |

```console
$ nq 'scripts.test' package.json
"vitest run"
$ nq 'orders.id' orders.json
["A-1", "A-2", "A-3", "A-4"]
$ nq 'it[level::text = "error"].msg' logs.jsonl
["GET /orders", "POST /login"]
$ nq 'entries(dependencies).key' package.json
["react", "zod"]
$ nq 'entries(dependencies)' package.json
[{"key": "react", "value": "^18.3.1"}, {"key": "zod", "value": "^3.23.0"}]
$ nq 'orders.items.{sku, q: qty ?? 1}' orders.json
[
  [{"sku": "B-001", "q": 2}, {"sku": "B-002", "q": 1}],
  {"sku": "B-003", "q": "1"},
  [{"sku": "B-001", "q": 1}, {"sku": "B-004", "q": 1}],
  []
]
$ nq 'count(orders::list(dynamic))' orders.json
4
```

`add` and `group_by` need types: a JSON value is [`dynamic`](dynamic.md), so cast
it, or read the file with `?infer=true`.

```console
$ nq 'sum(it.ms::list(int?))' app.ndjson
2461
$ nq 'group(it, by: {level}, into: {n: count(it)})' 'logs.jsonl?infer=true' -t table
level  n
─────  ─
info   4
warn   1
error  2
```

A path on a list keeps the list structure. It does not make a stream, and you
never write `[]`.
