---
type: language
title: "Example data"
summary: "The `customer`, `order` and `product` tables that the pages' examples query."
status: implemented
---

# Example data

Most examples use three tables:

- `customer`
  - `name`
  - `address`, a struct
  - `orders`, a list
    - `number`
    - `created`, a timestamp
    - `items`, a list
      - `name`
      - `price`
      - `quantity`
- `order`, with rows of the same shape as a customer's orders
- `product`
  - `name`
  - `description`
  - `price`

The shorter examples in the prose are not tied to these tables: they
use names such as `customers`, `rows`, `xs`, `nums` or `arr`, with the
value, type or fields the text around them gives, or, for `customers`,
fields like those of `customer`. `courses`, `students`, `results` and
`degrees` are the university catalog of the test corpus
(`python/tests/catalogs.py`): a course has `lectures` and `labs`, and a
student a `cohort`.
