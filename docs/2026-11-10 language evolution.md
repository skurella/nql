# Language evolution

## Direction

On a nested list, a projection should visit one list level at a time.
Aggregates and `group` should operate on the immediate elements of the
list they receive. To count each customer's orders, write
`customers.(count(orders))`. To count all orders together, write
`count(flatten(customers.orders))`.

For ordering, `sort` should take a key whose value determines how rows
compare. Wrap the key in `desc` to reverse its order or use `collate` to
choose how text is ordered. The same keys can be used with `min` and `max`.

**Agreed** marks settled decisions. **Punted** marks questions left open.

## Core model

### Projection over a nested list (Agreed)

On a list, both `.(…)` and `.{…}` evaluate their body once per
immediate element. For `arr = [[1, 2], [3]]`, both bind `it` first
to `[1, 2]` and then to `[3]`.

| Query | Intended result |
|---|---|
| `arr.(count(it))` | `[2, 1]` |
| `arr.(sum(it))` | `[3, 3]` |
| `arr.(it.(it + 1))` | `[[2, 3], [4]]` |

Parentheses group a path. A step following the closing parenthesis
applies to the result of the entire path. Suppose Ann has orders `o1`
and `o2`, and Bob has order `o3`. Then `customers.orders` produces
`[[o1, o2], [o3]]`.

| Query | What `it` means inside `count(it)` | Intended result |
|---|---|---|
| `customers.orders.(count(it))` | One order | Error. An order is a struct. |
| `(customers.orders).(count(it))` | One customer's list of orders | `[2, 1]` |
| `(customers.orders).{n: count(it)}` | One customer's list of orders | `[{n: 2}, {n: 1}]` |
| `customers.orders \| it.{n: count(it)}` | One customer's list of orders | `[{n: 2}, {n: 1}]` |

### `.` on optional values (Agreed)

`x.e` on a `T?` gives null for a null `x`, and the result is optional;
errors in `e` propagate only where `x` is present (see Execution). On a list that is not
optional, `.` binds each element as it is, so an optional element is
seen as `T?`. The pipe binds a whole optional value, null included. Optional types do not nest: an optional step inside an
optional step yields `T?`, not `T??`. The rest of optional values is
punted.

### Integer indexing (Agreed)

Extend brackets to accept an integer index. Check the index expression
in the same scope as a filter predicate. Its value must be independent
of the element being indexed, so `nums[it]` is a type error. It may
depend on an enclosing row. For example, in
`customers.(orders[count(orders) - 1])`, each customer's order count
determines the index into that customer's orders.

With the same orders for Ann and Bob, the position of `[0]` determines
which list it indexes.

| Query | Intended result |
|---|---|
| `customers.orders[0]` or `(customers.orders[0])` | `[o1, o3]` — the first order of each customer |
| `(customers.orders)[0]` | `[o1, o2]` — the first customer's list of orders |
| `customers.orders \| it[0]` | `[o1, o2]` — the first customer's list of orders |

### Precedence of `??` (Agreed)

The proposed `??` operator binds less tightly than `or` and more tightly
than the pipe. Repeated uses of `??` associate to the left. A default
inside a comparison needs parentheses, as in `total > (avg(xs) ?? 0)`.

Changed on 2026-12-06: `??` binds more tightly than comparison and less
tightly than arithmetic, as in Swift and Kotlin, so `total > avg(xs) ?? 0`
needs no parentheses.

## Functions

### Functions on nested lists (Agreed)

- **Aggregates operate on the immediate elements of their input list.**
  For `arr = [[1, 2], [3]]`, `count(arr)` counts the two inner lists.
  `sum(arr)` is a type error because each element is a list of numbers.
  To aggregate over all the numbers, use `flatten` explicitly:
  `count(flatten(arr))` gives `3` and `sum(flatten(arr))` gives `6`.
- **List functions such as `group` and `sort` take the list as it is.**
  `group` groups the immediate elements of its input. To group individual
  orders across customers, write `group(flatten(customers.orders), by: {status})`.
  To group each customer's orders separately, write
  `customers.(group(orders, by: {status}))`.

### Pointwise operations between two lists (Agreed)

A scalar function may lift at most one argument, applying the function
to each element through every list level.

Allow a binary operator on two lists once the type checker can establish
which elements pair. For example, `items.count * items.price` should
mean `items.(count * price)` because each count pairs with the price
of the same item. Comparing cardinalities alone can give a false match.
Ann and Bob can each have two orders from the same `orders` field.
That alone gives no reason to pair Ann's first order with Bob's first order.

### Window functions

A window function takes the list as its first argument.
`prefix(some_list, …)` calls the function directly. The equivalent
pipe form is `some_list | prefix(it, …)`.

A rank by descending grade can also be expressed by counting the rows
with a higher grade: `results.{r: it, rank: count(results[grade > r.grade]) + 1}`.

### Ordering via value wrappers (Agreed)

Direction and collation are functions that return a value whose type
orders differently, so `sort` only sorts by its keys' natural order and
reducers compose with them:

```
sort(sales, by: desc(date))
max(collate(customers.name, "de"))
```

## Execution

The language is defined per element. A body's errors propagate only
from the rows it applies to: each element a step receives, after any
earlier filter, and an optional value only where it is present. This
covers the whole body, not only the parts that depend on the element.
`and`, `or` and `??` propagate errors from their right side only where
the left side does not decide the result. The plan may evaluate whole
columns and row-independent parts up front, as long as an error from
elsewhere does not propagate.

## Punted

- Optional values beyond `.` and the pipe, including the typing of
  `??`.
- Hidden fields.
- Ordering (list versus bag), `zip`, compound sort keys, out-of-range
  indexes and slices.
- Window functions beyond `prefix`, `recurse`, `union`.
- Tagged unions.
