---
title: Every element
summary: A sample page with each thing a guide page can hold.
order: 1
section: Samples
---

# Every element

A paragraph with *emphasis*, **strong text**, `inline code` such as `customers.{name}`, and a
link to [the second page](second-page.md), to [a heading on it](second-page.md#a-second-heading),
to [a tutorial](../tutorials/first-steps.md), to [a heading here](#tables), to
[a file of the repository](../../../../../rust/guide/README.md) and to
[an outside site](https://example.com/).

## Lists

- A short item.
- An item with `code`, and a nested list:
  - nested once;
  - nested twice.
- The last item.

1. Install the tool.
2. Point it at a file.

## Tables

| Query                  | Gives                       | Rows |
|:-----------------------|:---------------------------:|-----:|
| `customers.name`       | the names                   |    3 |
| `count(customers)`     | how many there are          |    1 |
| `sum(customers.orders.items.quantity)` | a total over every order of every customer | 1 |

## Notes

> A block quote is a note. It can hold `code` and [links](second-page.md).
>
> It can have a second paragraph.

## Commands

A command and what it prints. The copy button copies the command only.

```console
$ nq 'customers.{name, orders: count(orders)}' shop.json
[{"name": "Alice", "orders": 2}, {"name": "Bob", "orders": 1}, {"name": "Carol", "orders": 0}]
$ cat shop.json | nq -o table 'it.customers.{name, total: sum(orders.items.quantity)}'
name    total
Alice       6
Bob         1
Carol       0
```

Wide output scrolls inside its block, and a command may take several lines:

```console no-run
$ nq 'flatten(customers.orders.items).{
    name,
    quantity,
    price
  }' shop.json
{"name": "Widget", "quantity": 4, "price": 2.5, "note": "a very long line of output that does not fit in the column at any width, so the block scrolls"}
...
```

## Code

```nql playground
customers.{name, spent: sum(orders.items.price)}
```

```nql
-- shown only, with no link to the playground
group(flatten(customers.orders), by: {status}, into: {n: count(it)})
```

```rust
# fn hidden_setup() {}
use nql_rust::Nql;

#[derive(Nql, Debug)]
struct Customer {
    name: String, // the customer's name
    orders: u32,
}

fn main() {
    let total = 3.5_f64;
    println!("{total}");
}
```

```yaml
# nq.yaml
sources:
  shop: "data/shop.json"   # a file
  limit: 25
  strict: true
```

```json
{"name": "Alice", "orders": [{"id": 1, "paid": false, "note": null}]}
```

```sql
-- the same question in SQL
SELECT c.name, COUNT(o.id) AS orders
FROM customers c LEFT JOIN orders o ON o.customer = c.id
GROUP BY c.name;
```

```sh
cargo install --path rust/crates/nql-cli --locked  # builds nq
export NQL_LOG=debug && echo "$NQL_LOG"
```

```
plain text, without a language
```

---

### A third-level heading

The end of the page.
