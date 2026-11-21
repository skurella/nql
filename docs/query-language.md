# NQL

Working document.

---

## Part I — Specification

### Logical Types

These are the types of values that can appear at any node in the Logical Query Plan (LQP). Primitive types (int, text, float, timestamp, …) are not specified here.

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

If any step in the path is nullable (`struct?`), null propagates automatically and the result type becomes nullable:

```
-- address: struct(city: text)?
address.city             -- text?  (null if address is absent)
```

No special operator is needed — `.` always propagates null. The result type makes the nullability explicit.

#### `table`

An unordered multiset of structs sharing the same field schema. The workhorse type — most queries produce and consume tables. Fields may themselves be tables or structs (the schema is not assumed to be flat).

```
table(name: text, orders: table(number: int, created: timestamp))
```

#### `ordered_table`

A `table` with a defined and stable row order. Ordering is part of the type because it gates which operations are valid (e.g. `.rank()` requires an `ordered_table`).

Operations fall into three categories with respect to ordering:

- **Introduces ordering**: `.order_by()`, `.recurse()` — always produce `ordered_table`
- **Preserves ordering**: filter `[]`, project `.{}`, relationship `.rel.{}`, slice `[:]`, `.prefix()` / `.suffix()` — `ordered_table` in, `ordered_table` out
- **Does not produce ordering**: scan (storage has no guaranteed order), `group()` (output sequence is undefined) — always produce plain `table`

An `ordered_table` is accepted anywhere a `table` is expected (it is a subtype).

Both projection and the relationship operator augment outer rows without changing their sequence, so outer ordering is preserved in both cases. The nested table produced by a relationship operator is itself an unordered `table` unless explicitly ordered.

---

### Nullability

Every type is non-nullable by default. A trailing `?` marks a type as nullable:

```
int       -- cannot be null
int?      -- may be null
struct(name: text, address: struct(street: text)?)   -- address is nullable, name is not
```

#### Propagation

Null propagates automatically through expressions. Any operation on a nullable value produces a nullable result — no special syntax required:

```
price * 0.9           -- float? if price: float?, float if price: float
address.city          -- text?  if address: struct?, text if address: struct
```

Casts are an exception — the output nullability is determined by the target type, not inferred from the source (see Casts and nullability below).

The type system tracks nullability at every step, so the output type always reflects whether null can appear.

#### Resolving nullability

Three ways to resolve a `T?` to `T`:

**`.or(default)`** — provide a fallback value:

```
price.or(0.0)              -- float? → float
address.city.or("unknown") -- text?  → text
```

**`!`** — assert non-null; runtime error if null. Shorthand for `.or_error()`:

```
price!                     -- float? → float, error if null
price.or_error()           -- equivalent
price.or_error("price must be set")   -- with message
```

**`.has_value()`** — filter nulls out; narrows the type in the result:
```
product[price.has_value()].{name, price}   -- price is float in the projection, not float?
```

#### Casts and nullability

`::type` requires the target type to explicitly match the source nullability — a mismatch is a compile error. This makes intent visible at the cast site:

```
created::date               -- timestamp  → date        ✓
created::date?              -- timestamp  → date?       ✓ always date?, regardless of source
maybe_created::date?        -- timestamp? → date?       ✓
maybe_created::date         -- compile error: source is nullable, target is not
maybe_created!::date        -- timestamp? → date, runtime error if null
```

#### Aggregates

`count`, `sum`, `any` and `all` have a natural value for an empty input, so they return a non-nullable result: `0` for `count` and `sum`, `false` for `any`, `true` for `all`. `avg`, `min` and `max` have none, so they return `T?`, which is null when there is nothing to aggregate. An aggregate reads every level of nesting beneath the row it is evaluated for (see [Aggregate](#aggregate-count-sum-avg-min-max-any-all)), so a customer with orders but no order items has an empty `avg(.order.order_item.price)`.

```
count(orders)             -- int   (0 if no orders)
sum(orders.total)         -- float (0 if no orders)
avg(orders.total)         -- float? (null if no orders)
max(orders.created)       -- timestamp? (null if no orders)
```

This means `avg`, `min` and `max` results almost always require null handling before use in a non-nullable context:

```
customer.{
    avg_order_value: avg(.order.total).or(0.0),   -- float, 0 for new customers
    last_order:      max(.order.created)           -- timestamp?, caller decides
}
```

#### Relationships

To-many relationships always return a plain `table` — possibly empty, never null. To-one relationships return `struct?` — the related entity may not exist:

```
customer.{ orders: .order.{*} }           -- table(...)   never null, may be empty
customer.{ address: .shipping_address }  -- struct(...)?  null if no shipping address
```

This distinction is load-bearing: an empty `table` and a null `struct?` mean different things and are handled differently by the type system.

#### Filters

Filter conditions must be `bool`, not `bool?`. Using a nullable value directly in a condition is a compile error — null must be resolved first:

```
product[price > 10]                             -- compile error if price: float?
product[price.or(0) > 10]                      -- null treated as 0
product[price.has_value()][price > 10]         -- filter nulls first; price is float in second filter
```

---

### Operations

Each operation is described by its input type(s), output type, and syntax form.

#### Scan

Read all rows from a named table or relationship.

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
- Bare `field` — shorthand for `field: field`. The name resolves like any other name (see Field Resolution and Frame Labels below), so it normally includes the input's field as-is (any type), and otherwise finds the nearest enclosing name
- An item without `name:` (in any brace body) takes the name its expression implies: a name implies itself, a `.{ ... }` step or a filter `[ ... ]` keeps the name of what it applies to. So `nested_field.{ ... }` is `nested_field: nested_field.{ ... }` (drill into a field and project sub-fields) and `orders[status = "open"]` is `orders: orders[status = "open"]`. Any other expression (a field path `a.b`, a `.( ... )` step, a pipe, a call, an operator, a literal, `it`) implies no name and needs `name:`
- `a.b.c` — field path: navigate into nested structs in expressions and filters without a full projection block
- `*` — include all fields (bare wildcard inside a block; `T.{*}` is equivalent to `T`)
- `.rel.{ ... }` — follow a schema-defined relationship (see Relationship operator below)

`nested_field.{ }` and `a.b` are complementary: use `.{ }` when projecting multiple sub-fields; use path syntax when referencing a single field in an expression or filter:

```
customer.{ address.{ street, city } }           -- project two sub-fields
customer[address.city = "NYC"].{ name }        -- path in filter condition
customer.{ city: address.city }                -- path in computed field
customer.{ coords: address.location.coords }   -- arbitrary depth
```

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

#### Order `.order_by()`

Impose a row order. The only operation that produces an `ordered_table`.

| Input | Output |
|-------|--------|
| `table` | `ordered_table` |
| `ordered_table` | `ordered_table` (replaces existing order) |

```
T.order_by(field desc, field2 asc)
```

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
product.order_by(price desc)[:10]       -- top 10 most expensive
product.order_by(price desc)[0]         -- single most expensive, returns struct
product.order_by(price)[10:20]          -- rows 11–20 (0-indexed)
product[:10]                            -- 10 arbitrary rows (no ordering)
```

---

#### Prefix `.prefix()`

Produces a per-row nested `table` of all values of a field from the first row up to and including the current row. Valid only on an `ordered_table`; the order defines what "preceding" means.

| Input           | Output          |
|-----------------|-----------------|
| `ordered_table` | `ordered_table` |

```
T.order_by(field).{ running: sum(.prefix(field)) }
```

Wrapped in any aggregate, `.prefix()` expresses running/cumulative window computations without a frame clause. A `.suffix()` operator covers trailing frames symmetrically.

---

#### Aggregate `count()` `sum()` `avg()` `min()` `max()` `any()` `all()`

Aggregates are functions: `count(x)`, `sum(x)`, `avg(x)`, `min(x)`, `max(x)`, `any(x)`, `all(x)`. An aggregate produces one value for the row it is evaluated in — the row of the enclosing projection `.{}` or `.()` or filter `[]`, or a single value at top level — and it reads everything nested beneath that row, however many levels deep:

```
sum(customers.orders.items.price)              -- grand total over every item
customers.{ t: sum(orders.items.price) }        -- one total per customer, across all its orders' items
customers.orders.{ t: sum(items.price) }        -- one total per order
customers[sum(orders.items.price) > 100]       -- customers whose items total over 100
count(courses.lectures)                        -- total number of lectures
courses.{ n: count(lectures) }                  -- number of lectures per course
courses.{ n: count(students) }                  -- students isn't nested in a course: the same total for every course
```

Where the aggregate stands decides what it is grouped by, so `sum(orders.items.price)` is a per-customer total in both `customers.{ ... }` and `customers[ ... ]`.

The argument must have something left to aggregate beneath the current row. `count(5)` is an error, and so is `sum(sum(courses.lectures.week))`: the inner `sum` already produces a single value.

To aggregate an expression over the rows of `T`, write it inside a value projection (`sum(T.(price * quantity))`) or name it in a projection first (`sum(T.{v: price * quantity}.v)`).

The order in which values reach an aggregate does not matter for `count`, `sum`, `avg`, `min`, `max`, `any` or `all`. An order-sensitive aggregate (such as a future `first` or `string_agg`) would take values from the outermost level first: all of the first order's items, then all of the second order's.

| Input | Output |
|-------|--------|
| `table` | `scalar` (`int` for `count`; `T` for `sum`; `bool` for `any` and `all`; `T?` for the others), one per row it is evaluated in |
| `ordered_table` | `scalar` (`int` for `count`; `T` for `sum`; `bool` for `any` and `all`; `T?` for the others), one per row it is evaluated in |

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

Partition a table by zero or more key fields. Produces a `table` of structs where each row contains the group key fields plus a `value` field — a nested `table` of the rows belonging to that group, without the fields the key already carries. A row field is left out of `value` when the `by:` struct has a field of the same name; such a key field must be that row field (`k`, `k: k`, `k: it.k`, or a sibling key that is it, as in `{g: k, k: g}`), otherwise give the key another name. Destroys ordering — output is always a plain `table`.

| Input   | Output  |
|---------|---------|
| `table` | `table` |

```
group(T, by: {key})
-- produces: table(key: ..., value: table(non_key_fields...))
```

The `by:` struct is evaluated for each row like the body of a projection over `T`, so a key can be any expression, including a struct or a list: `group(orders, by: {month: month(created)})`. Rows go in the same group when their keys are equal: structs field by field, lists element by element in order. Without `by:` the key is the whole row, as with `by: {*}`: `group(T)` finds the distinct rows of `T`, and `count(value)` gives how often each occurs.

A projection can be applied on the result to perform aggregation. Inside the block, `value` is the nested rows table and aggregate functions can be called on it:

```
group(T, by: {key}).{ key, count: count(value) }
```

`into:` builds each group's fields directly. It is evaluated once per group, with the key fields in scope, `it` the group's rows, and the rows' fields in scope as lists, which `*` expands; its fields follow the key fields. Leaving it out is `into: {value: it}`:

```
group(T, by: {key}, into: { count: count(it), total: sum(amount) })
group(T, by: {key}, into: {*})   -- each group as a struct of lists
group(T, by: {key}, into: { g => above_avg: g[amount > avg(g.amount)] })   -- `g` names the group's rows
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

Concatenates every list level of its argument beneath the enclosing context into one flat `table`. An argument with only one list level there has nothing to flatten and is an error. Always produces an unordered `table` — both outer and inner orderings are discarded.

| Input           | Output  |
|-----------------|---------|
| `table`         | `table` |
| `ordered_table` | `table` |

```
flatten(T.field)
```

---

#### Recurse `.recurse()`

Traverses a relationship repeatedly from a starting node or table. Always includes the starting node(s) and always produces an `ordered_table` — traversal depth defines the order. The step expression is evaluated in the context of each current row — the same correlated semantics as relationship operators.

The structure of each output row depends on what the step yields:

| Step output     | `.recurse()` output                                            |
|-----------------|----------------------------------------------------------------|
| `struct`        | `ordered_table` of those structs (one node per row)           |
| `table`         | `ordered_table` where each row has `value: table(...)`        |
| `ordered_table` | `ordered_table` where each row has `value: ordered_table(...)`|

Use `flatten(R.value)` on the result `R` of the second and third forms to produce a flat `table` of all nodes.

**Arguments:**

- **step** (positional) — struct block `{...}` evaluated per row to produce the next level
- **`traversal:`** — `bfs` (default, level-order), `dfs_pre` (pre-order), `dfs_post` (post-order)
- **`distinct:`** — a struct block `{...}` used to identify already-visited rows; rows whose projected value matches a previously seen row are skipped. Defaults to `{*}` (all fields), so cycles are always broken. Narrow it when the step adds computed fields that would make every row structurally unique under `{*}` — e.g. `distinct: {name}` when the step computes `depth: depth + 1`.

**Homogeneity:** the step must produce rows of the same schema as the seed. A schema
mismatch is a compile error.

```
product[name = "v1"][0].recurse({.successor})
product[name = "v1"][0].recurse({.successor}, distinct: {name})
product[name = "v1"][0].recurse({.successor[price < 100]}, traversal: dfs_post, distinct: {name})
```

Depth annotation — seed the starting row with a depth field, then increment it in the step:

```
product[name = "v1"][0].{*, depth: 0}
    .recurse({.successor.{*, depth: depth + 1}})
```

---

#### Relationship `.rel.{ }`

Follow a schema-defined relationship. Syntactically a dot-operator, used inside a projection block. At the LQP level it becomes a correlated sub-scan of the related table. Outer ordering is preserved; the produced nested table is itself unordered.

The `.{ }` projection block is optional. Omitting it is equivalent to `.{*}` — all fields are returned. This allows chaining directly into other operators:

```
order[number = 123].{ item_count: count(.product) }   -- no .{} needed before aggregating
```

| Input           | Output                                  |
|-----------------|-----------------------------------------|
| `table`         | `table` (outer order unchanged)         |
| `ordered_table` | `ordered_table` (outer order preserved) |

```
customer.{ orders: .order.{ number, created } }
```

For named relationships, the name is passed as an argument:

```
customer.{ shipping: .address(shipping).{ street } }
customer.{ billing: .address(billing).{ street } }
```

Reverse traversal — follow a relationship from the target side back to the source:

```
address.{ customers: .customer(of shipping).{ name } }
```

---

#### Field Resolution and Frame Labels

Inside a projection block, bare field names are resolved by walking up the scope stack — innermost frame first, then each enclosing projection frame outward. The first frame that contains the name wins.

```
race.{
    all_time_best: max(.result.time),
    results: .result.{
        *,
        slower_than_best: time - all_time_best  -- resolves to race frame
    }
}
```

When a name exists in multiple frames, qualify it with its frame label to disambiguate. A scan's label is the table name — available for free:

```
race.{
    all_time_best: max(.result.time),
    results: .result.{
        *,
        slower_than_best: time - race.all_time_best  -- unambiguous
    }
}
```

For expressions without an implicit name (unions, chained projections, filtered intermediates), assign a label with `as`:

```
(race_2023 union race_2024) as combined .{
    all_time_best: max(.result.time),
    results: .result.{
        *,
        slower_than_best: time - combined.all_time_best
    }
}
```

Every projection frame has exactly one label — either inherited from the scan name or given via `as`. A label is only required when a bare name would be ambiguous.

---

### Syntax Summary

| Construct | Form | Notes |
|-----------|------|-------|
| Scan | `Table` | bare name |
| Frame label | `T as name .{ }` | names a scope frame for explicit field qualification |
| Project | `T.{ fields }` | `.{*}` for all |
| Computed field | `name: expr` inside `.{}` | |
| Field path | `a.b.c` | navigate nested structs; null propagates automatically |
| Filter | `T[condition]` | chainable |
| Binder | `T.{t => fields}`, `T.(t => expr)`, `T[t => cond]`, `x \| xs => expr`, `group(T, by: {t => …}, into: {g => …})` | names the element (the pipe's left side, or what a function applies its argument to) instead of `it`; a nested step reaches it as `t` |
| Cast | `expr::type` | target type must match source nullability; compile error otherwise |
| Null assert | `expr!` | `T?` → `T`; runtime error if null; shorthand for `.or_error()` |
| Null coalesce | `expr.or(default)` | `T?` → `T`; substitute default if null |
| Null check | `expr.has_value()` | `T?` → `bool`; true if non-null; narrows type in filter |
| Order | `T.order_by(f desc)` | produces `ordered_table` |
| Slice | `T[:n]`, `T[n]`, `T[n:m]` | `[n]` → `struct`; non-deterministic on `table` |
| Aggregate | `count(T)`, `sum(T.f)` etc. | one value per enclosing row; reads every level nested beneath it |
| Prefix    | `T.prefix(field)`          | per-row nested table of preceding values   |
| Union     | `T union S`, `T union all S` | same schema required; produces `table`   |
| Distinct  | `T.distinct(fields)`       | sugar for `group` + drop `value`           |
| Group     | `group(T, by: {key}, into: {…})` | output has key fields + `into:`'s fields (default `value: table(...)`)|
| Flatten   | `flatten(T.field)`         | concatenates every list level beneath the context; produces `table` |
| Recurse   | `T.recurse({.rel})`        | always `ordered_table`; row structure follows step output type |
| Relationship | `T.{ name: .rel.{ fields } }` | dot-operator; correlated sub-scan |
| Named relationship | `T.{ name: .rel(name).{ fields } }` | disambiguation via argument |

---

## Part II — Examples

Schema used throughout:

```
create table customer(name text);
create table address(street text, zip_code text);
create table order(number int, created timestamp);
create table product(name text, description text, price float);

create relationship from customer to many order;
create relationship from many order to many product with (quantity int);
create relationship shipping from customer to many address;
create relationship billing from customer to many address;
create relationship successor from product to product;
```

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
customer.{orders: .order.{number}}      -- relationship: dot-operator, correlated sub-scan
```

---

### 3. Computed Fields

Computed fields use `name: expr` syntax:

```
product.{name, discounted_price: price * 0.9}
```

---

### 4. Type Casts

`::type` is a postfix cast operator (Postgres-inspired). The target type must match the nullability of the source — a mismatch is a compile error, forcing explicit intent:

```
order.{number, created::date}       -- timestamp  → date        ✓
order.{number, maybe_created::date?}     -- timestamp? → date?  ✓ explicit: null accepted
order.{number, maybe_created::date}      -- compile error: source is nullable, target is not
```

`!` asserts that a nullable value is non-null at runtime, producing a non-nullable type. It errors if the value is null:

```
order.{number, shipped!::date}      -- timestamp? → date, runtime error if null
```

`!` is also the shorthand for `.or_error()`:

```
price!            -- T? → T, equivalent to price.or_error()
price!::int       -- T? → int, assert then cast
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

A filter applied after a projection sees the projected fields — `.{}` and `[]` are separate chained operations, so names defined in `.{}` are in scope for the subsequent `[]`:

```
product.{discounted: price * 0.9}[discounted < 10]
```

---

### 6. Ordering

`.order_by()` produces an `ordered_table`:

```
product.{name, price}.order_by(price)
product.{name, price}.order_by(price desc, name asc)
```

Applies at any level, including nested:

```
customer.{
    name,
    orders: .order.{number, created}.order_by(created desc)
}
```

---

### 7. Slicing

Python-style slice syntax. Works on any `table` or `ordered_table`; non-deterministic without ordering. `[n]` returns a single row as a `struct`.

```
product.order_by(price desc)[:10]      -- top 10
product.order_by(price asc)[0]         -- single cheapest, returns struct
product.order_by(price)[10:20]         -- rows 11–20 (0-indexed)
product[:5]                            -- 5 arbitrary rows
```

---

### 8. Aggregation

Aggregates are functions: `count(x)`, `sum(x)`, `avg(x)`, `min(x)`, `max(x)`, `any(x)`, `all(x)`. An aggregate returns a **scalar** for the row it is evaluated in, reading everything nested beneath that row (see [Aggregate](#aggregate-count-sum-avg-min-max-any-all)):

```
-- total number of products (standalone scalar query)
count(product)

-- in a projection: one value per order row
order[number = 123].{
    number,
    item_count: count(.product),
    total_value: sum(.product.(price * quantity))
}
```

Standard aggregate functions: `count`, `sum`, `avg`, `min`, `max`, `any`, `all`.

**Aggregate on a filtered relation:**

```
order[number = 123].{
    cheap_item_count: count(.product[price < 10])
}
```

**Aggregate across several levels of nesting** — the aggregate reads every level beneath the row it is evaluated in:

```
customer.{
    name,
    items_total: sum(.order.order_item.(price * quantity))   -- per customer
}
customer.order.{
    number,
    items_total: sum(.order_item.(price * quantity))         -- per order
}
```

---

### 9. Grouping

`group` produces a table where each row has the key fields plus a `value` field containing the group's non-key fields:

```
order.{
    products: group(.product.{name, price, cheap: price < 10}, by: {cheap})
}
-- result: { products: [ { cheap: true,  value: [...] },
--                       { cheap: false, value: [...] } ] }
```

A projection on the result performs aggregation using `value`:

```
order.{
    products: group(.product.{name, price, quantity, cheap: price < 10}, by: {cheap}).{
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
        group(.product.{name, price, cheap: price < 10}, by: {cheap})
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

`successor` is a one-to-one relationship, so the step yields a `struct` and the result is a flat `ordered_table` of product nodes:

```
product[name = "v1"][0].recurse({.successor})
-- ordered_table(name: text, price: float, ...)
```

If the relationship were one-to-many (step yields `table`), the result has a `value` field per epoch; use `flatten` to get a flat unordered list:

```
flatten(product[name = "v1"][0].recurse({.successors}).value)
-- table(name: text, price: float, ...)
```

With depth annotation — narrow `distinct:` so the computed `depth` field doesn't make every row unique under `{*}` and break cycle detection:

```
product[name = "v1"][0].{*, depth: 0}
    .recurse({.successor.{*, depth: depth + 1}}, distinct: {name})
```

Filter the step — only follow successors under a price threshold:

```
product[name = "v1"][0].recurse({.successor[price < 100]}, distinct: {name})
```

DFS post-order traversal:

```
product[name = "v1"][0].recurse({.successor}, traversal: dfs_post, distinct: {name})
```

Starting from a table — all rows treated as the first level, traversals merged:

```
product[discontinued = false].recurse({.successor}, distinct: {name})
```

---

### 12. Window Functions (Per-Row Annotation)

`.rank()`, `.prefix()`, and similar per-row operators are available when projecting an `ordered_table`. Each row's position in the ordering is known, so these functions can reference it without any grouping step. Use `*` to re-emit all original fields alongside the computed annotation.

**Rank** — annotate each order with its recency rank within that customer:

```
customer.{
    name,
    orders: .order.{number, created}.order_by(created desc).{
        recency_rank: .rank(),
        *
    }
}
```

Equivalent to SQL `RANK() OVER (PARTITION BY customer ORDER BY created DESC)`, but naturally nested rather than flat.

**Running total** — cumulative order value per customer:

```
customer.{
    name,
    orders: .order.{number, created, total}.order_by(created).{
        running_total: sum(.prefix(total)),
        *
    }
}
```

---

## Part III — Complex Examples

Schema used throughout:

```
create table customer(name text);
create table order(number int, created timestamp);
create table order_item(price float, quantity int);
create table shipment(cost float, shipped timestamp);

create relationship from customer to many order;
create relationship from order to many order_item;
create relationship from order to many shipment;
```

---

### 1. Lifetime spend and shipping cost per customer

For each customer, sum the value of all order items and the total shipping cost across all their orders.

**This language:**

```
customer.{
    name,
    order_count:    count(.order),
    items_total:    sum(.order.order_item.(price * quantity)),
    shipping_total: sum(.order.shipment.cost)
}
```

Each relationship is a separate correlated sub-scan. `.order.order_item` and `.order.shipment` are evaluated independently — items and shipments never fan out against each other, so no double-counting is possible.

`.order.order_item.price` is nested two levels beneath the customer row (customer → order → item). `sum` reads every level beneath the row it is evaluated in, so it produces one total per customer across all of that customer's orders' items.

The argument to `sum` does not need to be flattened first. Passing the flattened table instead — `sum(flatten(.order.order_item).{v: price * quantity}.v)`, where `flatten(.order.order_item)` is one flat table of the customer's order items — gives the same per-customer total.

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

Malloy knows `order_item` and `shipment` are independent `join_many` relationships off `order`. It compiles each path-aggregate to a separate subquery automatically — the same fix as the correct SQL, without requiring the programmer to write it.
