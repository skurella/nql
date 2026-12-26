---
title: First steps
summary: A sample tutorial that asks a file two questions.
order: 1
---

Start with a JSON file of customers. Read [every element](../docs/elements.md) for what a page holds.

## Ask for names

```console
$ nq 'customers.name' shop.json
["Alice", "Bob", "Carol"]
```

## Count the orders

```nql playground
customers.{name, orders: count(orders)}
```
