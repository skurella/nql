---
title: Keep a shop's customers current
summary: Customers with their orders, kept in another table as rows change, and sent to a second process.
order: 8
needs: postgres
---

# Keep a shop's customers current

A support tool wants one row per customer with their orders inside, and wants it current. Here
`$SHOP_URL` is a Postgres database loaded with the examples' `shop.sql`, on a server with
`wal_level = logical`.

The query is the document:

```console
$ nq 'customers[:2].{id, name, orders: orders.{id, status}}' $SHOP_URL
[
  {
    "id": 1,
    "name": "Ada Byron",
    "orders": [
      {"id": 101, "status": "shipped"},
      {"id": 103, "status": "shipped"},
      {"id": 108, "status": "new"}
    ]
  },
  {
    "id": 2,
    "name": "Bruno Keller",
    "orders": [{"id": 102, "status": "shipped"}, {"id": 106, "status": "paid"}]
  }
]
```

## Keep it in a table

`live-shop.yaml` keeps it as the table `customer_orders`, in the same database:

```yaml
# nq.yaml
sources:
  shop: {package: postgres, url: "${SHOP_URL}"}
queries:
  customer_orders: 'shop.customers.{id, name, orders: orders.{id, status}}'
views:
  customer_orders: {to: {package: postgres, url: "${SHOP_URL}", table: customer_orders, key: [id]}}
state: out/shop-state
```

```console
$ nq run --once --config live-shop.yaml
customer_orders: 6 rows, up to date
customer_orders: wrote 6 rows to public.customer_orders
$ psql "$SHOP_URL" -c 'select name, orders from customer_orders where id = 6'
     name     | orders
--------------+--------
 Farid Haddad | []
(1 row)
```

The list is a JSON column. Now a customer buys something:

```console
$ psql "$SHOP_URL" -qc "insert into orders (id, customer_id, status, placed_at) values (111, 6, 'new', now())"
$ nq run --once --config live-shop.yaml
customer_orders: 6 rows, up to date
customer_orders: wrote 6 rows to public.customer_orders
$ psql "$SHOP_URL" -c 'select name, orders from customer_orders where id = 6'
     name     |             orders
--------------+--------------------------------
 Farid Haddad | [{"id": 111, "status": "new"}]
(1 row)
```

The second run did not read the tables again. Postgres keeps what happened meanwhile in a
replication slot of the view's own, `nq_shop_customer_orders` (the source and the view), and
`state:` says how far the view got. Without `--once`, `nq run` stays
and the row changes as the order is committed.

## Send it to a second process

`-t changes` writes the result as [changes](../docs/change-logs.md), and another `nq` holds the
value. This could be `| ssh other nq …`. Here the order is paid while the first one follows:

```console
$ (sleep 2; psql "$SHOP_URL" -qc "update orders set status = 'paid' where id = 111") & timeout -s INT 5 nq --follow 'customers[id = 6].{name, orders: orders.{id, status}}' $SHOP_URL -t changes | nq --follow it changes:- -o copy.json
wrote 1 row to copy.json
$ cat copy.json
[
  {
    "name": "Farid Haddad",
    "orders": [
      {
        "id": 111,
        "status": "paid"
      }
    ]
  }
]
```

This one keeps no state, so its slot goes with the process and it starts over each time.

When you are done with a slot, drop it: a slot that nobody reads holds back the server's log.

```console
$ psql "$SHOP_URL" -qAtc "select pg_drop_replication_slot('nq_shop_customer_orders')"
```
