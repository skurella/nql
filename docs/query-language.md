# NQL

Working document.

---

## Part I — Specification

### Logical Types

These are the types of values that can appear at any node in the Logical Query Plan (LQP). Primitive types (int, text, float, timestamp, …) are specified in [types.md](types.md).

#### `scalar`

A single primitive value. Produced by arithmetic, comparison, cast, or aggregate expressions.

#### `struct`

A single record with named fields. Each field may itself be a `scalar`, `struct`, `table`, or `ordered_table`. Produced by projecting a single entity or constructing a record in a query expression.

```
struct(name: text, address: struct(street: text, zip_code: text))
```

Nested struct fields are navigated with `.` path syntax:

```
address.city
address.country.code     -- arbitrary depth
```

If a step in the path is optional (`struct?`), the step gives null when the value is null, and the result type becomes optional:

```
-- address: struct(city: text)?
address.city             -- text?  (null if address is null)
```

#### `table`

An unordered multiset of structs sharing the same field schema. The workhorse type — most queries produce and consume tables. Fields may themselves be tables or structs (the schema is not assumed to be flat).

```
table(name: text, orders: table(number: int, created: timestamp))
```

#### `ordered_table`

A `table` with a defined and stable row order. For example, a prefix needs a defined order to determine which values precede each position.

Operations fall into three categories with respect to ordering:

- **Introduces ordering**: `sort()`, `recurse()` — always produce `ordered_table`
- **Preserves ordering**: filter `[]`, project `.{}`, slice `[:]`, prefixes and suffixes — `ordered_table` in, `ordered_table` out
- **Does not produce ordering**: scan (storage has no guaranteed order), `group()` (output sequence is undefined) — always produce plain `table`

An `ordered_table` is accepted anywhere a `table` is expected (it is a subtype).

---

### Optional values

No type is optional by default. A trailing `?` marks a type as optional. The typing rules are in [types.md](types.md#optional-values).

```
int       -- cannot be null
int?      -- may be null
struct(name: text, address: struct(street: text)?)   -- address is optional, name is not
```

#### Propagation

Null propagates through steps, operators and functions. A step or a scalar operator on an optional value gives an optional result; `!` and `??` resolve it:

```
price * 0.9           -- float? if price: float?, float if price: float
address.city          -- text?  if address: struct?
```

Casts are an exception — whether the output is optional is determined by the target type, not inferred from the source (see Casts and optional types below).

The type system tracks at every step whether a type is optional, so the output type always reflects whether null can appear.

#### Resolving optional values

Two ways to resolve a `T?` to `T`, and a test:

**`??`** — provide a fallback value:

```
price ?? 0.0               -- float? → float
address.city ?? "unknown"  -- text?  → text
```

**`!`** — assert present; runtime error if null:

```
price!                     -- float? → float, error if null
```

**`has_value(x)`** — test for a value; a filter on it does not change the field's type:
```
product[has_value(price)].{name, price}    -- price is still float?
```

#### Casts and optional types

`::type` requires an optional target type for an optional source — a mismatch that way is a compile error. This makes intent visible at the cast site:

```
created::date               -- timestamp  → date        ✓
created::date?              -- timestamp  → date?       ✓ always date?, regardless of source
maybe_created::date?        -- timestamp? → date?       ✓
maybe_created::date         -- compile error: source is optional, target is not
maybe_created!::date        -- timestamp? → date, runtime error if null
```

#### Aggregates

`count`, `sum`, `any` and `all` have a natural value for an empty input, so their result is not optional for a list that is not optional (a null list gives null: for `zs: list(int)?`, `count(zs)` is `int?`): `0` for `count`, zero of the element type for `sum`, `false` for `any`, `true` for `all`. `min` and `max` have none, so they return `T?`, and `avg` returns `float?`; each is null when there is nothing to aggregate. This is the static result type even for data that is never empty: if two rows have marks `[6, 8]` and `[]`, `rows.(avg(marks))` is `[7.0, null]` and `rows.(sum(marks))` is `[14, 0]`. `count` counts every element of a present list, including null elements: for `marks = [null, 8]`, `count(marks)` is `2`. `single` gives its one element as it is, so its result is optional exactly when the element is: for `marks = [null, 8]`, `single(marks[not has_value(it)])` is null. The other aggregates do not accept optional elements: `sum(marks)` is a compile error, and `sum(marks.(it ?? 0))` is `8`.

An element whose computation failed ([error propagation](types.md#error-propagation)) makes `sum`, `min`, `max` and `avg` fail. `count` does not read its elements, so it counts a failed one like any other. `single` gives its one element as it is, a failed one included. `any` and `all` join their elements with `or` and `and`: for `xs = [1, 2, 3]`, `any(xs.(1 // (it - 2) > -5))` is `true`, since a true element decides, and `any(xs.(1 // (it - 2) > 5))` fails.

```
count(orders)             -- int   (0 if no orders)
sum(orders.total)         -- float (0 if no orders)
avg(orders.total)         -- float? (null if no orders)
max(orders.created)       -- timestamp? (null if no orders)
```

This means `avg`, `min` and `max` results almost always require null handling before use where an optional value is not allowed:

```
customer.{
    avg_order_value: avg(orders.total) ?? 0.0,    -- float, 0 for new customers
    last_order:      max(orders.created)           -- timestamp?, caller decides
}
```

#### Filters

Filter conditions must be `bool`, not `bool?`. Using an optional value directly in a condition is a compile error — null must be resolved first:

```
product[price > 10]                             -- compile error if price: float?
product[(price ?? 0) > 10]                     -- null treated as 0
product[has_value(price)][price! > 10]         -- filter nulls first; price is still float?, so assert
```

---

### Operations

Each operation is described by its input type(s), output type, and syntax form.

#### Scan

Read all rows from a named table.

| Input             | Output  |
|-------------------|---------|
| schema definition | `table` |

```
customer          -- bare name: scan, returns table
```

---

#### Project `.{ }`

`.{}` is the projection operator — shorthand for `.project(...)`. Selects, renames, computes, or drills into fields of the *current* entity. Applied to a `table`, `ordered_table`, or `struct`.

| Input           | Output                            |
|-----------------|-----------------------------------|
| `table`         | `table` (preserves unordered)     |
| `ordered_table` | `ordered_table` (preserves order) |
| `struct`        | `struct`                          |

```
T.{ field, name: expr, nested_field.{ subfield } }
```

- `name: expr` — compute a field
- Bare `field` — shorthand for `field: field`. The name resolves like any other name (see Field Resolution below), so it normally includes the input's field as-is (any type), and otherwise finds the nearest enclosing name
- A field without `name:` (in any struct) takes the name its expression implies: a name implies itself, and a `.{ ... }` step, a filter `[ ... ]` or `!` keeps the name of what it applies to. So `nested_field.{ ... }` is `nested_field: nested_field.{ ... }` (drill into a field and project sub-fields), `orders[status = "open"]` is `orders: orders[status = "open"]`, and `phone!` is `phone: phone!`. Any other expression (a field path `a.b`, a `.( ... )` step, a pipe, a call, an operator, a literal, `it`) implies no name and needs `name:`
- `a.b.c` — field path: navigate into nested structs in expressions and filters without a full projection block
- `*` — include all fields (bare wildcard inside a block; `T.{*}` is equivalent to `T` if `T` is a struct or a list of structs)

`nested_field.{ }` and `a.b` are complementary: use `.{ }` when projecting multiple sub-fields; use path syntax when referencing a single field in an expression or filter:

```
customer.{ address.{ street, city } }           -- project two sub-fields
customer[address.city = "NYC"].{ name }        -- path in filter condition
customer.{ city: address.city }                -- path in computed field
customer.{ coords: address.location.coords }   -- arbitrary depth
```

Suppose each customer has a `name` and a list of orders with an `id`.

| Query | Result |
|---|---|
| `customers.orders.{x: it}` | One list per customer. Each list contains one struct per order, with that order in `x`. |
| `(customers.orders).{x: it}`, `customers.orders \| it.{x: it}` | One struct per customer, with that customer's list of orders in `x`. |
| `customers.orders.{id, who: name}` | Error when only the customer has a `name`. |
| `customers.(orders.{id, who: name})` | Each order gets its customer's name because the orders struct projection is inside the customer value projection. |
| `arr.(count(it))`, with `arr = [[1, 2], [3]]` | `[2, 1]`. The projection counts `[1, 2]` and `[3]` separately. |

---

#### Current input and pipe

In a projection or filter, `it` names the current element. For example,
`nums.(it * 2)` doubles each number. A binder names an input for use in
a nested step. Suppose a course titled `Algebra` has a lecture titled
`Matrices`. This query returns both titles for each lecture:

```
courses.(c => lectures.{lecture_title: title, course_title: c.title})
```

For that lecture, `title` gives `Matrices`. The binder `c` names the
enclosing course, so `c.title` gives `Algebra`. The [scope rules](scope.md)
describe how binders and bare field names resolve.

A pipe `x | e` evaluates `e` once with the entire value of `x` bound to
`it`. Pass that value explicitly wherever the expression needs it.
Bare field names still resolve in the enclosing scope. For example,
in `customers.(orders | count(it))`, `it` is the customer's list of orders.

Prefer a direct call for one operation and a pipe for a chain:

```
count(orders)
orders | group(it, by: {status}) | sort(it, by: status)
```

In `nums | sort(it, by: desc(it))`, the first `it` is the list and the
second is the number whose sort key is being computed. Writing
`sort(nums, by: desc(it))` makes that distinction explicit.

---

#### Filter `[ ]`

Retain only rows matching a boolean predicate. Applied to tables and
ordered tables. Struct-shaped inputs expose their fields directly inside
the predicate.

| Input | Output |
|-------|--------|
| `table` | `table` |
| `ordered_table` | `ordered_table` (preserves order) |

```
T[condition]
customers[age >= 30]
```

---

#### List literal `[ ]`

A list of its elements, in the written order. A `[` that starts an
expression starts a list literal; after an expression it is a filter. Each
element is evaluated per row of the enclosing context, and the literal gives
one list per row. A list of lists stays nested: `flatten` concatenates.
The elements' types are in [types.md](types.md#list-literals).

```
[1, 2, 3][it > 1]                         -- [2, 3]
rows.([mark, bonus ?? 0])                 -- [[7, 2], [8, 0]], for rows = [{mark: 7, bonus: 2}, {mark: 8, bonus: null}]
customers[any(["NL", "DE"] = country)]    -- customers in either country
flatten([[1, 2], [3]])                    -- [1, 2, 3]
```

---

#### Order `sort(x, by: key)`

The planned `sort(x, by: key)` evaluates the key once per element of `x` and orders the rows by the key’s natural order.

| Input | Output |
|-------|--------|
| `table` | `ordered_table` |
| `ordered_table` | `ordered_table` (replaces existing order) |

```
sort(sales, by: desc(date))
```

`desc(date)` returns a key whose order is reversed, so the latest date comes first.
`collate(name, "de")` returns a text key ordered using German collation.
Other functions use that same ordering. For example, `max(collate(customers.name, "de"))` finds the last name in German collation order.

---

#### Slice `[n]` `[:n]` `[n:]` `[n:m]`

Select a row by index or a range of rows. Uses Python-style slice syntax inside `[]`, distinguished from a filter by the presence of integers and `:` rather than a boolean expression.

| Form    | Input           | Output          | Notes                         |
|---------|-----------------|-----------------|-------------------------------|
| `[n]`   | `table`         | `struct`        | arbitrary row                 |
| `[n]`   | `ordered_table` | `struct`        | single row by index           |
| `[:n]`  | `table`         | `table`         | N arbitrary rows              |
| `[:n]`  | `ordered_table` | `ordered_table` | first n rows, order preserved |
| `[n:]`  | `table`         | `table`         | skip N arbitrary rows         |
| `[n:]`  | `ordered_table` | `ordered_table` | skip first n rows             |
| `[n:m]` | `table`         | `table`         | M-N arbitrary rows            |
| `[n:m]` | `ordered_table` | `ordered_table` | rows n to m                   |

On an unordered `table`, row indices are non-deterministic. Slicing is valid but results may vary across executions.

```
sort(product, by: desc(price))[:10]       -- top 10 most expensive
sort(product, by: desc(price))[0]         -- single most expensive, returns struct
sort(product, by: price)[10:20]          -- rows 11–20 (0-indexed)
product[:10]                            -- 10 arbitrary rows (no ordering)
```

---

#### Prefix

The planned function `prefix(x, of: v, into: {…})` takes an ordered list.
For each row, it collects the values of `v` from the first row through
the current row. Inside `into`, `it` is that list of values. The fields
computed by `into` are added to the current row. By default, `of` selects
the row itself and `into` is `{value: it}`.

A suffix extends from the current row through the last row.

| Input           | Output          |
|-----------------|-----------------|
| `ordered_table` | `ordered_table` |

---

#### Aggregate `count()` `single()` `sum()` `avg()` `min()` `max()` `any()` `all()`

An aggregate produces one value from the immediate elements of its input list.
For example, suppose two courses have two lectures and one lecture respectively:

| Query | Result |
|---|---|
| `count(courses.lectures)` | `2` (one list of lectures per course) |
| `count(flatten(courses.lectures))` | `3` (one element per lecture) |
| `courses.(count(lectures))` | `[2, 1]` (one count per course) |

`sum` expects numeric elements. To sum prices across several lists of items,
flatten them first. Inside an order, `items.price` is already a list of numbers.

```
sum(flatten(customers.orders.items.price))      -- grand total over every item
customers.{ t: sum(flatten(orders.items.price)) } -- one total per customer
customers.orders.{ t: sum(items.price) }        -- one total per order
customers[sum(flatten(orders.items.price)) > 100]
courses.{ n: count(students) }                  -- the same total student count for every course
```

The argument must be a list. Both `count(5)` and `sum(sum(items.price))`
are errors. In the latter, the inner sum of one order's prices is a scalar.

`single(x)` is the one element of `x`, whatever it is: a struct, a list, or
null. Any other number of elements, zero included, is an execution error
([where it propagates](types.md#error-propagation)). It is the scalar
subquery: unlike taking the first element, it fails when a match is not
unique.

```
courses.{title, staff_title: single(staff[name = staff_name]).title}
single(degrees[name = "MEng Electronic Engineering"].years.year)  -- [1, 2]
```

The lists inside the element no longer belong to the row of `x` they came
from, so `single` gives the first list on each path into the element (the
element itself when it is a list) a fresh alignment
([alignment-identity.md](alignment-identity.md)).

To aggregate an expression over the rows of `T`, write it inside a value projection (`sum(T.(price * quantity))`) or name it in a projection first (`sum(T.{v: price * quantity}.v)`).

The order in which values reach an aggregate does not matter for `count`, `single`, `sum`, `avg`, `min`, `max`, `any` or `all`.

| Input | Output |
|-------|--------|
| `table` | `scalar` (`int` for `count`; `T` for `sum`; `bool` for `any` and `all`; `T?` for `min` and `max`; `float?` for `avg`), or the element for `single`, one per row it is evaluated in |
| `ordered_table` | `scalar` (`int` for `count`; `T` for `sum`; `bool` for `any` and `all`; `T?` for `min` and `max`; `float?` for `avg`), or the element for `single`, one per row it is evaluated in |

```
count(T)
sum(T.field)
```

Used inside a projection to produce a named scalar field:
```
entity.{ name: count(T) }
```

---

#### Union `union` / `union all`

Combine two tables of identical schema into one. `union` deduplicates rows; `union all` retains all rows including duplicates. Both operands must have the same field schema — a mismatch is a compile error. Always produces a plain `table` (ordering is discarded).

| Input           | Output  |
|-----------------|---------|
| `table`         | `table` |
| `ordered_table` | `table` |

```
T union S
T union all S
```

---

#### Group `group()`

`group` groups the immediate elements of its input list. If each customer has a list of orders, the placement of `group` determines which orders can belong to the same group.

| Query | Result |
|---|---|
| `group(flatten(customers.orders), by: {status})` | One group per status across all customers. |
| `customers.(group(orders, by: {status}))` | One list of status groups per customer. |

Partition a table by zero or more key fields. Produces a `table` of structs where each row contains the group key fields plus a `value` field — a nested `table` of the rows belonging to that group, without the fields the key already carries. A row field is left out of `value` when the `by:` struct has a field of the same name; such a key field must be that row field (`k`, `k: k`, `k: it.k`, or a sibling key that is it, as in `{g: k, k: g}`), otherwise give the key another name. Destroys ordering — output is always a plain `table`.

| Input   | Output  |
|---------|---------|
| `table` | `table` |

```
group(T, by: {key})
-- produces: table(key: ..., value: table(non_key_fields...))
```

The `by:` struct is evaluated for each row like the struct of a projection over `T`, so a key can be any expression, including a struct or a list: `group(orders, by: {month: month(created)})`. Rows go in the same group when their keys are equal: structs field by field, lists element by element in order. For each `by:` field, the rows where it is null form their own key. Without `by:` the key is the whole row, as with `by: {*}`: `group(T)` finds the distinct rows of `T`, and `count(value)` gives how often each occurs.

A projection can be applied on the result to perform aggregation. Inside the block, `value` is the nested rows table and aggregate functions can be called on it:

```
group(T, by: {key}).{ key, count: count(value) }
```

`into:` builds each group's fields directly. It is evaluated once per group, with the key fields in scope, `it` the group's rows, and the rows' fields in scope as lists, which `*` expands; its fields follow the key fields. Leaving it out is `into: {value: it}`:

```
group(T, by: {key}, into: { count: count(it), total: sum(amount) })
group(T, by: {key}, into: {*})   -- each group as a struct of lists
group(T, by: {key}, into: { g => above_avg: g[amount > avg(g.amount)!] })   -- `g` names the group's rows; a group is never empty
```

`.distinct(fields)` is syntactic sugar for a `group` that immediately projects away the `value` field:

```
T.distinct(key)
-- equivalent to:
group(T, by: {key}).{key}
```

Multiple fields are comma-separated:

```
T.distinct(name, category)
-- equivalent to:
group(T, by: {name, category}).{name, category}
```

Omitting the argument is equivalent to all fields:

```
T.distinct()
-- equivalent to:
group(T).{*}
```

---

#### Flatten `flatten(x)`

Concatenates every list level of its argument beneath the enclosing context into one flat `table`. A null inner list adds no elements. An argument with only one list level there has nothing to flatten and is an error. Always produces an unordered `table` — both outer and inner orderings are discarded.

| Input           | Output  |
|-----------------|---------|
| `table`         | `table` |
| `ordered_table` | `table` |

```
flatten(T.field)
```

---

#### Recurse `recurse(start, step)`

Repeatedly evaluate a step for each current row, beginning with the starting node or table. The result is an `ordered_table` that includes the starting rows and follows the specified traversal order.

The structure of each output row depends on what the step yields:

| Step output     | `recurse` output                                            |
|-----------------|----------------------------------------------------------------|
| `struct`        | `ordered_table` of those structs (one node per row)           |
| `table`         | `ordered_table` where each row has `value: table(...)`        |
| `ordered_table` | `ordered_table` where each row has `value: ordered_table(...)`|

Use `flatten(R.value)` on the result `R` of the second and third forms to produce a flat `table` of all nodes.

**Arguments:**

- **step** (positional) — an expression evaluated per row to produce the next level
- **`traversal:`** — `bfs` (default, level-order), `dfs_pre` (pre-order), `dfs_post` (post-order)
- **`distinct:`** — a struct block `{...}` used to identify already-visited rows; rows whose projected value matches a previously seen row are skipped. Defaults to `{*}` (all fields), so cycles are always broken. Narrow it when the step adds computed fields that would make every row structurally unique under `{*}` — e.g. `distinct: {name}` when the step computes `depth: depth + 1`.

**Homogeneity:** the step must produce rows of the same schema as the seed. A schema
mismatch is a compile error.

```
recurse(categories[name = "Electronics"], c => c.subcategories)
```

---

#### Field Resolution

In the example below, each race has a nested table field named `results`. Inside a projection block, bare field names are resolved by walking up the scope stack — innermost frame first, then each enclosing projection frame outward. The first frame that contains the name wins.

```
race.{
    all_time_best: max(results.time),
    results: results.{
        *,
        slower_than_best: time - all_time_best  -- resolves to race frame
    }
}
```

---

### Syntax Summary

| Construct | Form | Notes |
|-----------|------|-------|
| Scan | `Table` | bare name |
| Project | `T.{ fields }` | `.{*}` for all |
| Computed field | `name: expr` inside `.{}` | |
| Field path | `a.b.c` | navigate nested structs; skips a null value |
| Filter | `T[condition]` | chainable |
| List literal | `[e1, e2, …]` | in the written order; a `[` after an expression is a filter |
| Binder | `T.{t => fields}`, `T.(t => expr)`, `T[t => cond]`, `x \| xs => expr`, `group(T, by: {t => …}, into: {g => …})`; a struct literal takes none | names the element (the pipe's left side, or what a function applies its argument to) instead of `it`; a nested step reaches it as `t` |
| Cast | `expr::type` | an optional source needs an optional target; a mismatch that way is a compile error |
| Null assert | `expr!` | `T?` → `T`; runtime error if null |
| Null coalesce | `expr ?? default` | `T?` → `T` (`T?` if the default is optional); substitute default if null |
| Null check | `has_value(expr)` | `T?` → `bool`; true if present |
| Order | `sort(T, by: desc(f))` | produces `ordered_table` |
| Slice | `T[:n]`, `T[n]`, `T[n:m]` | `[n]` → `struct`; non-deterministic on `table` |
| Aggregate | `count(T)`, `sum(T.f)`, `single(T)` etc. | one value from the immediate elements of the input list |
| Prefix    | `prefix(x, of: v, into: {…})` | adds fields computed from the prefix to each row |
| Union     | `T union S`, `T union all S` | same schema required; produces `table`   |
| Distinct  | `T.distinct(fields)`       | sugar for `group` + drop `value`           |
| Group     | `group(T, by: {key}, into: {…})` | output has key fields + `into:`'s fields (default `value: table(...)`)|
| Flatten   | `flatten(T.field)`         | concatenates every list level beneath the context; produces `table` |
| Recurse | `recurse(start, step)` | always `ordered_table`; row structure follows step output type |
| Comment | `-- text` | runs to the end of the line; `1--1` is `1` followed by a comment, so write `1 - -1` |

#### Arithmetic

`+`, `-`, `*` and `%` give an `int` for two `int`s and a `float` otherwise. `/` always gives a `float`: `7 / 2` is `3.5`. `//` divides two `int`s and rounds down, toward negative infinity: `7 // 2` is `3` and `-7 // 2` is `-4`; a `float` operand is a compile error. `%` is floored the same way, so the result takes the divisor's sign and `a = (a // b) * b + a % b`. Dividing by zero, with `/`, `//` or `%`, is a runtime error ([where it propagates](types.md#error-propagation)).

#### Operator precedence

| Precedence (tightest first) | Operators and constructs |
|---|---|
| 1 | Path steps, function calls, postfix brackets `[ ]` and `!` |
| 2 | Unary `-` |
| 3 | `*`, `/`, `//`, `%` |
| 4 | `+`, `-` |
| 5 | `??` |
| 6 | `=`, `!=`, `<`, `<=`, `>`, `>=` |
| 7 | `not` |
| 8 | `and` |
| 9 | `or` |
| 10 | Pipe `\|` |

A comparison takes two operands. Write `low < x and x < high` to test both bounds.
Path steps group from the right: in `x.a.b` the step `a.b` is applied to
each element of `x`, though a later step does not see an earlier step's
names. A bracket groups the same way: `x.a[p]` filters what `a` gives for
each element of `x` ([scope.md](scope.md)).
Other binary operators at the same precedence, `??` included, group from the left, so
`a - b - c` means `(a - b) - c`. The pipe binds last, so
`orders | count(it) + 1` means `orders | (count(it) + 1)`.

---

## Part II — Examples

The examples use three tables. A customer has a `name`, an `address` struct
and an `orders` list. Each order has a `number`, a `created` timestamp and
an `items` list with `name`, `price` and `quantity` on each item.
The top-level `order` table contains rows of the same shape. The `product`
table has `name`, `description` and `price` fields.

---

### 1. Reading a Table

The simplest query — return all rows and all fields:

```
customer        -- bare identifier: valid, returns all fields
customer.{*}     -- explicit wildcard: equivalent
```

---

### 2. Projection

Select specific fields:

```
customer.{name}
product.{name, price}
```

`.{*}` selects all fields explicitly; bare `table` is equivalent to `table.{*}`.

A bare identifier inside `.{}` is shorthand for `name: name`; when it names a field of the input it returns that field as-is — it may be a scalar, a struct, or a table. `.{}` can be applied to a field to drill in and project specific sub-fields.

```
customer.{name}                        -- scalar field: returned as-is
customer.{address.{street}}             -- stored nested struct: drill in and project
customer.{orders.{number}}              -- project the number from each nested order
```

---

### 3. Computed Fields

Computed fields use `name: expr` syntax:

```
product.{name, discounted_price: price * 0.9}
```

---

### 4. Type Casts

`::type` is a postfix cast operator (Postgres-inspired). An optional source needs an optional target type — a mismatch that way is a compile error, forcing explicit intent:

```
order.{number, created::date}       -- timestamp  → date        ✓
order.{number, maybe_created::date?}     -- timestamp? → date?  ✓ explicit: null accepted
order.{number, maybe_created::date}      -- compile error: source is optional, target is not
```

`!` asserts that an optional value is present at runtime, producing a type that is not optional. It errors if the value is null:

```
order.{number, shipped!::date}      -- timestamp? → date, runtime error if null
price!::int                         -- T? → int, assert then cast
```

---

### 5. Filtering (Selection)

Filter with `[condition]` before the projection:

```
customer[name = "Seb"].{name}
product[price < 10].{name, price}
```

**Multiple conditions:**

```
product[price < 10 and name = "eraser"].{name}
product[price < 10][name = "eraser"].{name}    -- chained: consecutive filter operations
```

**Filter without projection** — returns all fields:

```
product[price < 10]
```

**Filtering on a computed value:**

```
product[price * 0.9 < 10].{name, price}
```

A filter after a step applies to what that step gives for each element, so to filter a projection's rows, put the projection in parentheses. The filter then sees the projected fields:

```
(product.{discounted: price * 0.9})[discounted < 10]
```

---

### 6. Ordering

`sort()` produces an `ordered_table`:

```
sort(product.{name, price}, by: price)
sort(product.{name, price}, by: desc(price))
```

Each customer's orders can be sorted separately. In `sort(customer.orders, by: created)`,
each element is a list of orders, so `created` cannot serve as the key there.
Calling `sort` inside the customer projection gives it one customer's orders:

```
customer.{
    name,
    orders: sort(orders.{number, created}, by: desc(created))
}
```

---

### 7. Slicing

Python-style slice syntax. Works on any `table` or `ordered_table`; non-deterministic without ordering. `[n]` returns a single row as a `struct`.

```
sort(product, by: desc(price))[:10]      -- top 10
sort(product, by: price)[0]         -- single cheapest, returns struct
sort(product, by: price)[10:20]         -- rows 11–20 (0-indexed)
product[:5]                            -- 5 arbitrary rows
```

---

### 8. Aggregation

An aggregate can run at the top level or once per order inside a projection.

```
-- total number of products (standalone scalar query)
count(product)

-- in a projection: one value per order row
order[number = 123].{
    number,
    item_count: count(items),
    total_value: sum(items.(price * quantity))
}
```

Standard aggregate functions: `count`, `single`, `sum`, `avg`, `min`, `max`, `any`, `all`.

**Aggregate on a filtered relation:**

```
order[number = 123].{
    cheap_item_count: count(items[price < 10])
}
```

**Aggregate across several levels of nesting** — flatten a customer's item lists to compute one total for that customer:

```
customer.{
    name,
    items_total: sum(flatten(orders.items).(price * quantity))   -- per customer
}
customer.orders.{
    number,
    items_total: sum(items.(price * quantity))         -- per order
}
```

---

### 9. Grouping

`group` produces a table where each row has the key fields plus a `value` field containing the group's non-key fields:

```
order.{
    products: group(items.{name, price, cheap: price < 10}, by: {cheap})
}
-- result: { products: [ { cheap: true,  value: [...] },
--                       { cheap: false, value: [...] } ] }
```

A projection on the result performs aggregation using `value`:

```
order.{
    products: group(items.{name, price, quantity, cheap: price < 10}, by: {cheap}).{
        cheap,
        count: count(value),
        total: sum(value.(price * quantity))
    }
}
-- result: { products: [ { cheap: true, count: 3, total: 8.50 },
--                       { cheap: false, count: 1, total: 24.99 } ] }
```

**Top-level grouping:**

```
group(order.{date: created::date}, by: {date}).{
    date,
    order_count: count(value)
}
```

---

### 10. Flatten

`flatten(x)` concatenates the nested tables of `x` into one flat unordered `table`. Carrying the outer row's fields into each inner row first gives lateral join semantics.

Annotate each row with a group-level aggregate, then flatten back to a flat table:

```
order.{
    products: flatten(
        group(items.{name, price, cheap: price < 10}, by: {cheap})
            .(value.{cheap, group_count: count(value), *})
    )
}
-- table(cheap: bool, group_count: int, name: text, price: float)
-- every product row carries its group's count
```

This is the `group` equivalent of a SQL window function — annotate rows with group-level values without collapsing them.

`flatten(group(T, by: {k}).(value.{k, *}))` groups rows and immediately ungroups them, returning the original rows as a plain unordered `table`. This can be useful deliberately — for example, to strip ordering from an `ordered_table`.

---

### 11. Recursive Traversal

Suppose each category has a `name` and a list of `subcategories`.
Starting at Electronics, each step reads the current category's subcategories:

```
recurse(categories[name = "Electronics"], c => c.subcategories)
```

The step produces a table, so each output row has a `value` field holding
a list of categories. Applying `flatten` to that column collects all visited
categories in one table.

To record depth, give the starting rows a depth of zero and add one at
each step. Using `name` as the key lets the traversal recognize a category
it has already visited even when it reaches it at a different depth.

```
recurse(
    categories[name = "Electronics"].{*, depth: 0},
    c => c.subcategories.{*, depth: c.depth + 1},
    distinct: {name}
)
```

---

### 12. Prefix and running totals

```
sort(transactions, by: ts) | prefix(
    it,
    of: amount,
    into: {running_total: sum(it)}
)
```

Each transaction keeps its `ts` and `amount` fields and gains a
`running_total`. For amounts `[10, 4, 7]` in timestamp order, the last
transaction's prefix contains all three amounts, so its running total is `21`.

---

## Part III — Complex Examples

In the NQL example, each customer has an `orders` list. Each order has
an `items` list with `price` and `quantity`, and a separate `shipments` list
with a `cost` per shipment. The SQL examples use separate tables for those
same records.

---

### 1. Lifetime spend and shipping cost per customer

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
