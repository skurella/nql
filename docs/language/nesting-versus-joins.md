---
type: language
title: "Nesting versus joins"
summary: "Lifetime spend and shipping cost per customer in NQL, in SQL (wrong and right) and in Malloy: nested lists avoid the fan-out of a join."
status: implemented
---

# Nesting versus joins

In the NQL example, each customer has an `orders` list. Each order has
an `items` list with `price` and `quantity`, and a separate `shipments` list
with a `cost` per shipment. The SQL examples use separate tables for those
same records.

The tables are the [example data](example-data.md), and
[names](names.md#a-table-inside-a-row) shows how a filter inside a
projection joins two tables.

## Lifetime spend and shipping cost per customer

For each customer, sum the value of all order items and the total shipping cost across all their orders.

**This language:**

```
customer.{
    name,
    order_count:    count(orders),
    items_total:    sum(flatten(orders.items).(price * quantity)),
    shipping_total: sum(flatten(orders.shipments.cost))
}
```

The query totals items and shipments independently. If one order contains
three items and two shipments, the first sum reads three item values and
the second reads two shipping costs.

**SQL — naive (wrong):**

```
SELECT
    c.name,
    COUNT(DISTINCT o.id)        AS order_count,
    SUM(i.price * i.quantity)   AS items_total,   -- inflated: each item repeats per shipment
    SUM(s.cost)                 AS shipping_total  -- inflated: each shipment repeats per item
FROM customer c
JOIN order o        ON o.customer_id = c.id
JOIN order_item i   ON i.order_id    = o.id
JOIN shipment s     ON s.order_id    = o.id
GROUP BY c.id, c.name;
```

The join of `order_item` and `shipment` onto `order` produces a cross product of items × shipments per order. An order with 3 items and 2 shipments yields 6 rows — every item appears twice and every shipment appears three times, inflating both sums.

**SQL — correct:**

```
SELECT
    c.name,
    o.order_count,
    i.items_total,
    s.shipping_total
FROM customer c
JOIN (SELECT customer_id, COUNT(*) AS order_count
      FROM order GROUP BY customer_id) o ON o.customer_id = c.id
JOIN (SELECT o.customer_id, SUM(i.price * i.quantity) AS items_total
      FROM order o JOIN order_item i ON i.order_id = o.id
      GROUP BY o.customer_id) i ON i.customer_id = c.id
JOIN (SELECT o.customer_id, SUM(s.cost) AS shipping_total
      FROM order o JOIN shipment s ON s.order_id = o.id
      GROUP BY o.customer_id) s ON s.customer_id = c.id;
```

Each side is aggregated independently in a subquery before being joined back. Correct, but the fan-out hazard is entirely the programmer's responsibility to avoid.

**Malloy:**

```malloy
run: customer -> {
    group_by: name
    aggregate:
        order_count    is order.count()
        items_total    is order.order_item.sum(order_item.price * order_item.quantity)
        shipping_total is order.shipment.sum(shipment.cost)
}
```

Malloy compiles the item and shipping aggregates to separate subqueries, as in the SQL example above.
