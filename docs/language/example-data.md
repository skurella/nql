---
type: language
title: "Example data"
summary: "The `customer`, `order` and `product` tables that the pages' examples query."
status: implemented
---

# Example data

Most examples use three tables. A customer has a `name`, an `address` struct
and an `orders` list. Each order has a `number`, a `created` timestamp and
an `items` list with `name`, `price` and `quantity` on each item.
The top-level `order` table contains rows of the same shape. The `product`
table has `name`, `description` and `price` fields.

The shorter examples in the prose are not tied to these tables: they
use names such as `customers`, `rows`, `xs`, `nums` or `arr`, with the
value, type or fields the text around them gives, or, for `customers`,
fields like those of `customer`. `courses`, `students`, `results` and
`degrees` are the university catalog of the test corpus
(`python/tests/catalogs.py`): a course has `lectures` and `labs`, and a
student a `cohort`.
