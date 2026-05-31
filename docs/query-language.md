# NQL

Working document.

---

## Part I — Specification

### Logical Types

These are the types of values that can appear at any node in the Logical Query Plan (LQP). A type is a combination of three building blocks: **scalars**, **`struct(...)`** records, and **`[]`** arrays.

A type is written as an ordinary expression in the one grammar — `int`, `struct(name: text)`, `text[]` are expressions whose inferred type is `TypeType`, the type of a type value. (Using a type where a data value is expected is currently an error; this groundwork is what later enables type aliasing and the `::` cast operator.) See `docs/types.md` for the surface syntax and how it relates to the planner's cardinality-bearing types.

#### `scalar`

A single primitive value, e.g. `int`, `text`, `float`, `bool`, `timestamp`. Produced by arithmetic, comparison, cast, or aggregate expressions.

#### `struct`

A single record with named fields. Each field is itself any type — a scalar, a nested `struct`, or an array. Produced by projecting a single entity or constructing a record in a query expression.

```nql
struct(name: text, address: struct(street: text, zip_code: text))
```

Nested struct fields are navigated with `.` path syntax:

```nql
address.city
address.country.code     -- arbitrary depth
```

If any step in the path is nullable (`struct?`), null propagates automatically and the result type becomes nullable:

```nql
-- address: struct(city: text)?
address.city             -- text?  (null if address is absent)
```

No special operator is needed — `.` always propagates null. The result type makes the nullability explicit.

#### `[]` — arrays

A postfix `[]` makes an **array**: an unordered multiset of the thing it follows, all sharing one schema. A **table** is therefore written `struct(...)[]` — an array of structs.

```nql
struct(name: text, orders: struct(number: int, created: timestamp)[])[]
```

Because `[]` is just an axis, it composes. A struct field whose type is itself `struct(...)[]` is a nested (table-valued) field. A bare array of scalars — for example the result of `customers.name` — is written `text[]`. Stacking `[]` nests axes: `float[][]` is a nested array of floats. A reader is trusted to see `struct(a: int)[]` as "a table with a column `a`"; there is no dedicated `table(...)` notation.

#### Ordered tables

A `struct(...)[]` may carry a defined and stable row order. Ordering is part of the type because it gates which operations are valid (e.g. `.rank()` requires an ordered table).

Operations fall into three categories with respect to ordering:

- **Introduces ordering**: `.order_by()`, `.recurse()` — always produce ordered `struct(...)[]`
- **Preserves ordering**: filter `[]`, project `{}`, relationship `.rel{}`, slice `[:]`, `.prefix()` / `.suffix()` — ordered `struct(...)[]` in, ordered `struct(...)[]` out
- **Does not produce ordering**: scan (storage has no guaranteed order), `.group_by()` (output sequence is undefined) — always produce plain `struct(...)[]`

An ordered `struct(...)[]` is accepted anywhere a `struct(...)[]` is expected (it is a subtype).

Both projection and the relationship operator augment outer rows without changing their sequence, so outer ordering is preserved in both cases. The nested table produced by a relationship operator is itself an unordered `struct(...)[]` unless explicitly ordered.

---

### Nullability

Every type is non-nullable by default. A trailing `?` marks a type as nullable:

```nql
int       -- cannot be null
int?      -- may be null
struct(name: text, address: struct(street: text)?)   -- address is nullable, name is not
```

#### Propagation

Null propagates automatically through expressions. Any operation on a nullable value produces a nullable result — no special syntax required:

```nql
price * 0.9           -- float? if price: float?, float if price: float
address.city          -- text?  if address: struct?, text if address: struct
```

Casts are an exception — the output nullability is determined by the target type, not inferred from the source (see Casts and nullability below).

The type system tracks nullability at every step, so the output type always reflects whether null can appear.

#### Resolving nullability

Three ways to resolve a `T?` to `T`:

**`.or(default)`** — provide a fallback value:

```nql
price.or(0.0)              -- float? → float
address.city.or("unknown") -- text?  → text
```

**`!`** — assert non-null; runtime error if null. Shorthand for `.or_error()`:

```nql
price!                     -- float? → float, error if null
price.or_error()           -- equivalent
price.or_error("price must be set")   -- with message
```

**`.has_value()`** — filter nulls out; narrows the type in the result:
```nql
product[price.has_value()]{name, price}   -- price is float in the projection, not float?
```

#### Casts and nullability

`::type` requires the target type to explicitly match the source nullability — a mismatch is a compile error. This makes intent visible at the cast site:

```nql
created::date               -- timestamp  → date        ✓
created::date?              -- timestamp  → date?       ✓ always date?, regardless of source
maybe_created::date?        -- timestamp? → date?       ✓
maybe_created::date         -- compile error: source is nullable, target is not
maybe_created!::date        -- timestamp? → date, runtime error if null
```

#### Aggregates

`count()` always returns `int` (zero for an empty table). All other aggregates return `T?` — the result is null when applied to an empty table:

```nql
orders.count()           -- int   (0 if no orders)
orders.avg(total)         -- float? (null if no orders)
orders.max(created)       -- timestamp? (null if no orders)
```

This means aggregate results almost always require null handling before use in a non-nullable context:

```nql
customer{
    avg_order_value: .order.avg(total).or(0.0),   -- float, 0 for new customers
    last_order:      .order.max(created)           -- timestamp?, caller decides
}
```

#### Relationships

To-many relationships always return a plain `struct(...)[]` — possibly empty, never null. To-one relationships return `struct?` — the related entity may not exist:

```nql
customer{ orders: .order{*} }           -- struct(...)[]  never null, may be empty
customer{ address: .shipping_address }  -- struct(...)?   null if no shipping address
```

This distinction is load-bearing: an empty `struct(...)[]` and a null `struct?` mean different things and are handled differently by the type system.

#### Filters

Filter conditions must be `bool`, not `bool?`. Using a nullable value directly in a condition is a compile error — null must be resolved first:

```nql
product[price > 10]                             -- compile error if price: float?
product[price.or(0) > 10]                      -- null treated as 0
product[price.has_value()][price > 10]         -- filter nulls first; price is float in second filter
```

---

### Operations

Each operation is described by its input type(s), output type, and syntax form.

#### Scan

Read all rows from a named table or relationship.

| Input             | Output          |
|-------------------|-----------------|
| schema definition | `struct(...)[]` |

```nql
customer          -- bare name: scan, returns table
```

---

#### Project `{ }`

`{}` is the projection operator — shorthand for `.project(...)`. Selects, renames, computes, or drills into fields of the *current* entity. Applied to a `struct(...)[]`, ordered `struct(...)[]`, or `struct`.

| Input                   | Output                                    |
|-------------------------|-------------------------------------------|
| `struct(...)[]`         | `struct(...)[]` (preserves unordered)     |
| ordered `struct(...)[]` | ordered `struct(...)[]` (preserves order) |
| `struct`                | `struct`                                  |

```nql
T{ field, name: expr, nested_field{ subfield } }
```

- Bare `field` — include the field as-is (any type)
- `name: expr` — compute a field; name is required
- `nested_field{ ... }` — drill into a stored `struct` or nested `struct(...)[]` field and project sub-fields; invalid on `scalar`
- `a.b.c` — field path: navigate into nested structs in expressions and filters without a full projection block
- `*` — include all fields (bare wildcard inside a block; `{*}` as a standalone expression is equivalent)
- `.rel{ ... }` — follow a schema-defined relationship (see Relationship operator below)

`nested_field{ }` and `a.b` are complementary: use `{}` when projecting multiple sub-fields; use path syntax when referencing a single field in an expression or filter:

```nql
customer{ address{ street, city } }           -- project two sub-fields
customer[address.city = "NYC"]{ name }        -- path in filter condition
customer{ city: address.city }                -- path in computed field
customer{ coords: address.location.coords }   -- arbitrary depth
```

---

#### Filter `[ ]`

Retain only rows matching a boolean predicate. Applied to tables and
ordered tables. Struct-shaped inputs expose their fields directly inside
the predicate.

| Input                   | Output                                    |
|-------------------------|-------------------------------------------|
| `struct(...)[]`         | `struct(...)[]`                           |
| ordered `struct(...)[]` | ordered `struct(...)[]` (preserves order) |

```nql
T[condition]
customers[age >= 30]
```

---

#### Order `.order_by()`

Impose a row order. The only operation that produces an ordered `struct(...)[]`.

| Input                   | Output                                            |
|-------------------------|---------------------------------------------------|
| `struct(...)[]`         | ordered `struct(...)[]`                           |
| ordered `struct(...)[]` | ordered `struct(...)[]` (replaces existing order) |

```nql
T.order_by(field desc, field2 asc)
```

---

#### Slice `[n]` `[:n]` `[n:]` `[n:m]`

Select a row by index or a range of rows. Uses Python-style slice syntax inside `[]`, distinguished from a filter by the presence of integers and `:` rather than a boolean expression.

| Form    | Input                   | Output                  | Notes                         |
|---------|-------------------------|-------------------------|-------------------------------|
| `[n]`   | `struct(...)[]`         | `struct`                | arbitrary row                 |
| `[n]`   | ordered `struct(...)[]` | `struct`                | single row by index           |
| `[:n]`  | `struct(...)[]`         | `struct(...)[]`         | N arbitrary rows              |
| `[:n]`  | ordered `struct(...)[]` | ordered `struct(...)[]` | first n rows, order preserved |
| `[n:]`  | `struct(...)[]`         | `struct(...)[]`         | skip N arbitrary rows         |
| `[n:]`  | ordered `struct(...)[]` | ordered `struct(...)[]` | skip first n rows             |
| `[n:m]` | `struct(...)[]`         | `struct(...)[]`         | M-N arbitrary rows            |
| `[n:m]` | ordered `struct(...)[]` | ordered `struct(...)[]` | rows n to m                   |

On an unordered `struct(...)[]`, row indices are non-deterministic. Slicing is valid but results may vary across executions.

```nql
product.order_by(price desc)[:10]       -- top 10 most expensive
product.order_by(price desc)[0]         -- single most expensive, returns struct
product.order_by(price)[10:20]          -- rows 11–20 (0-indexed)
product[:10]                            -- 10 arbitrary rows (no ordering)
```

---

#### Prefix `.prefix()`

Produces a per-row nested `struct(...)[]` of all values of a field from the first row up to and including the current row. Valid only on an ordered `struct(...)[]`; the order defines what "preceding" means.

| Input                   | Output                  |
|-------------------------|-------------------------|
| ordered `struct(...)[]` | ordered `struct(...)[]` |

```nql
T.order_by(field){ running: .prefix(field).sum() }
```

Combined with any aggregate, `.prefix()` expresses running/cumulative window computations without a frame clause. A `.suffix()` operator covers trailing frames symmetrically.

---

#### Aggregate `.count()` `.sum()` `.avg()` `.min()` `.max()`

Collapse a `struct(...)[]` or ordered `struct(...)[]` to a `scalar`. `.count()` always returns a non-nullable `int`. All other aggregates return `T?` — null when the input is empty.

| Input                   | Output                                            |
|-------------------------|---------------------------------------------------|
| `struct(...)[]`         | `scalar` (`int` for `count`; `T?` for all others) |
| ordered `struct(...)[]` | `scalar` (`int` for `count`; `T?` for all others) |

```nql
T.count()
T.sum(expr)
```

Used inside a projection to produce a named scalar field:
```nql
entity{ name: T.count() }
```

---

#### Union `union` / `union all`

Combine two tables of identical schema into one. `union` deduplicates rows; `union all` retains all rows including duplicates. Both operands must have the same field schema — a mismatch is a compile error. Always produces a plain `struct(...)[]` (ordering is discarded).

| Input                   | Output          |
|-------------------------|-----------------|
| `struct(...)[]`         | `struct(...)[]` |
| ordered `struct(...)[]` | `struct(...)[]` |

```nql
T union S
T union all S
```

---

#### Group `.group_by()`

Partition a table by zero or more key fields. Produces a `struct(...)[]` where each row contains the group key fields plus a `value` field — a nested `struct(...)[]` of the non-key fields from rows belonging to that group. Destroys ordering — output is always a plain `struct(...)[]`.

| Input           | Output          |
|-----------------|-----------------|
| `struct(...)[]` | `struct(...)[]` |

```nql
T.group_by(key)
-- produces: struct(key: ..., value: struct(non_key_fields...)[])[]
```

A projection can be applied on the result to perform aggregation. Inside the block, `value` is the nested rows table and aggregate functions can be called on it:

```nql
T.group_by(key){ key, count: value.count() }
```

`.distinct(fields)` is syntactic sugar for a `group_by` that immediately projects away the `value` field:

```nql
T.distinct(key)
-- equivalent to:
T.group_by(key){key}
```

Multiple fields are comma-separated, matching `group_by` argument syntax:

```nql
T.distinct(name, category)
-- equivalent to:
T.group_by(name, category){name, category}
```

Omitting the argument is equivalent to all fields:

```nql
T.distinct()
-- equivalent to:
T.group_by(*){*}
```

---

#### Flatten `.flatten()`

Unnests a named field that contains a nested `struct(...)[]` or ordered `struct(...)[]`, producing a flat `struct(...)[]`. Each inner row is combined with the non-field columns of its outer row (lateral join semantics). Always produces an unordered `struct(...)[]` — both outer and inner orderings are discarded.

| Input                   | Output          |
|-------------------------|-----------------|
| `struct(...)[]`         | `struct(...)[]` |
| ordered `struct(...)[]` | `struct(...)[]` |

```nql
T.flatten(field)
```

`.flatten()` also accepts a relationship expression directly as its argument. This is syntactic sugar — the relationship is first projected into a named field, then flattened:

```nql
T.flatten(.rel)
-- equivalent to:
T{*, _rel: .rel}.flatten(_rel)
```

---

#### Recurse `.recurse()`

Traverses a relationship repeatedly from a starting node or table. Always includes the starting node(s) and always produces an ordered `struct(...)[]` — traversal depth defines the order. The step expression is evaluated in the context of each current row — the same correlated semantics as relationship operators.

The structure of each output row depends on what the step yields:

| Step output             | `.recurse()` output                                                              |
|-------------------------|----------------------------------------------------------------------------------|
| `struct`                | ordered `struct(...)[]` of those structs (one node per row)                      |
| `struct(...)[]`         | ordered `struct(...)[]` where each row has `value:` an unordered `struct(...)[]` |
| ordered `struct(...)[]` | ordered `struct(...)[]` where each row has `value:` an ordered `struct(...)[]`   |

Use `.flatten(value)` after the second and third forms to produce a flat `struct(...)[]` of all nodes.

**Arguments:**

- **step** (positional) — projection block evaluated per row to produce the next level
- **`traversal:`** — `bfs` (default, level-order), `dfs_pre` (pre-order), `dfs_post` (post-order)
- **`distinct:`** — a projection `{...}` used to identify already-visited rows; rows whose projected value matches a previously seen row are skipped. Defaults to `{*}` (all fields), so cycles are always broken. Narrow it when the step adds computed fields that would make every row structurally unique under `{*}` — e.g. `distinct: {name}` when the step computes `depth: depth + 1`.

**Homogeneity:** the step must produce rows of the same schema as the seed. A schema
mismatch is a compile error.

```nql
product[name = "v1"][0].recurse({.successor})
product[name = "v1"][0].recurse({.successor}, distinct: {name})
product[name = "v1"][0].recurse({.successor[price < 100]}, traversal: dfs_post, distinct: {name})
```

Depth annotation — seed the starting row with a depth field, then increment it in the step:

```nql
product[name = "v1"][0]{*, depth: 0}
    .recurse({.successor{*, depth: depth + 1}})
```

---

#### Relationship `.rel{ }`

Follow a schema-defined relationship. Syntactically a dot-operator, used inside a projection block. At the LQP level it becomes a correlated sub-scan of the related table. Outer ordering is preserved; the produced nested table is itself unordered.

The `{ }` projection block is optional. Omitting it is equivalent to `{*}` — all fields are returned. This allows chaining directly into other operators:

```nql
order[number = 123]{ item_count: .product.count() }   -- no {} needed before .count()
```

| Input                   | Output                                          |
|-------------------------|-------------------------------------------------|
| `struct(...)[]`         | `struct(...)[]` (outer order unchanged)         |
| ordered `struct(...)[]` | ordered `struct(...)[]` (outer order preserved) |

```nql
customer{ orders: .order{ number, created } }
```

For named relationships, the name is passed as an argument:

```nql
customer{ shipping: .address(shipping){ street } }
customer{ billing: .address(billing){ street } }
```

Reverse traversal — follow a relationship from the target side back to the source:

```nql
address{ customers: .customer(of shipping){ name } }
```

---

#### Field Resolution and Frame Labels

Inside a projection block, bare field names are resolved by walking up the scope stack — innermost frame first, then each enclosing projection frame outward. The first frame that contains the name wins.

```nql
race{
    all_time_best: .result.flatten(time).max(),
    results: .result{
        *,
        slower_than_best: time - all_time_best  -- resolves to race frame
    }
}
```

When a name exists in multiple frames, qualify it with its frame label to disambiguate. A scan's label is the table name — available for free:

```nql
race{
    all_time_best: .result.flatten(time).max(),
    results: .result{
        *,
        slower_than_best: time - race.all_time_best  -- unambiguous
    }
}
```

For expressions without an implicit name (unions, chained projections, filtered intermediates), assign a label with `as`:

```nql
(race_2023 union race_2024) as combined {
    all_time_best: .result.flatten(time).max(),
    results: .result{
        *,
        slower_than_best: time - combined.all_time_best
    }
}
```

Every projection frame has exactly one label — either inherited from the scan name or given via `as`. A label is only required when a bare name would be ambiguous.

---

### Syntax Summary

| Construct          | Form                              | Notes                                                                  |
|--------------------|-----------------------------------|------------------------------------------------------------------------|
| Scan               | `Table`                           | bare name                                                              |
| Frame label        | `T as name { }`                   | names a scope frame for explicit field qualification                   |
| Project            | `T{ fields }`                     | `{*}` for all                                                          |
| Computed field     | `name: expr` inside `{}`          | name required                                                          |
| Field path         | `a.b.c`                           | navigate nested structs; null propagates automatically                 |
| Filter             | `T[condition]`                    | chainable                                                              |
| Cast               | `expr::type`                      | target type must match source nullability; compile error otherwise     |
| Null assert        | `expr!`                           | `T?` → `T`; runtime error if null; shorthand for `.or_error()`         |
| Null coalesce      | `expr.or(default)`                | `T?` → `T`; substitute default if null                                 |
| Null check         | `expr.has_value()`                | `T?` → `bool`; true if non-null; narrows type in filter                |
| Order              | `T.order_by(f desc)`              | produces ordered `struct(...)[]`                                       |
| Slice              | `T[:n]`, `T[n]`, `T[n:m]`         | `[n]` → `struct`; non-deterministic on `struct(...)[]`                 |
| Aggregate          | `T.count()` etc.                  | produces `scalar`                                                      |
| Prefix             | `T.prefix(field)`                 | per-row nested table of preceding values                               |
| Union              | `T union S`, `T union all S`      | same schema required; produces `struct(...)[]`                         |
| Distinct           | `T.distinct(fields)`              | sugar for `group_by` + drop `value`                                    |
| Group              | `T.group_by(key)`                 | output has key fields + `value: struct(...)[]`                         |
| Flatten            | `T.flatten(field)`                | unnests a nested table field; produces `struct(...)[]`                 |
| Recurse            | `T.recurse({.rel})`               | always ordered `struct(...)[]`; row structure follows step output type |
| Relationship       | `T{ name: .rel{ fields } }`       | dot-operator; correlated sub-scan                                      |
| Named relationship | `T{ name: .rel(name){ fields } }` | disambiguation via argument                                            |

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

```nql
customer        -- bare identifier: valid, returns all fields
customer{*}     -- explicit wildcard: equivalent
```

---

### 2. Projection

Select specific fields:

```nql
customer{name}
product{name, price}
```

`{*}` selects all fields explicitly; bare `T` is equivalent to `T{*}`.

A bare identifier inside `{}` returns the field as-is — it may be a scalar, a struct, or a table. `{}` can be applied to a struct or table field to drill in and project specific sub-fields; it is not valid on scalars.

```nql
customer{name}                        -- scalar field: returned as-is
customer{address{street}}             -- stored nested struct: drill in and project
customer{orders: .order{number}}      -- relationship: dot-operator, correlated sub-scan
```

---

### 3. Computed Fields

Computed fields use `name: expr` syntax:

```nql
product{name, discounted_price: price * 0.9}
```

A name is required for every computed field. An unnamed computed expression is a compile error.

---

### 4. Type Casts

`::type` is a postfix cast operator (Postgres-inspired). The target type must match the nullability of the source — a mismatch is a compile error, forcing explicit intent:

```nql
order{number, created::date}       -- timestamp  → date        ✓
order{number, maybe_created::date?}     -- timestamp? → date?  ✓ explicit: null accepted
order{number, maybe_created::date}      -- compile error: source is nullable, target is not
```

`!` asserts that a nullable value is non-null at runtime, producing a non-nullable type. It errors if the value is null:

```nql
order{number, shipped!::date}      -- timestamp? → date, runtime error if null
```

`!` is also the shorthand for `.or_error()`:

```nql
price!            -- T? → T, equivalent to price.or_error()
price!::int       -- T? → int, assert then cast
```

---

### 5. Filtering (Selection)

Filter with `[condition]` before the projection:

```nql
customer[name = "Seb"]{name}
product[price < 10]{name, price}
```

**Multiple conditions:**

```nql
product[price < 10 and name = "eraser"]{name}
product[price < 10][name = "eraser"]{name}    -- chained: consecutive filter operations
```

**Filter without projection** — returns all fields:

```nql
product[price < 10]
```

**Filtering on a computed value:**

```nql
product[price * 0.9 < 10]{name, price}
```

A filter applied after a projection sees the projected fields — `{}` and `[]` are separate chained operations, so names defined in `{}` are in scope for the subsequent `[]`:

```nql
product{discounted: price * 0.9}[discounted < 10]
```

---

### 6. Ordering

`.order_by()` produces an ordered `struct(...)[]`:

```nql
product{name, price}.order_by(price)
product{name, price}.order_by(price desc, name asc)
```

Applies at any level, including nested:

```nql
customer{
    name,
    orders: .order{number, created}.order_by(created desc)
}
```

---

### 7. Slicing

Python-style slice syntax. Works on any `struct(...)[]` or ordered `struct(...)[]`; non-deterministic without ordering. `[n]` returns a single row as a `struct`.

```nql
product.order_by(price desc)[:10]      -- top 10
product.order_by(price asc)[0]         -- single cheapest, returns struct
product.order_by(price)[10:20]         -- rows 11–20 (0-indexed)
product[:5]                            -- 5 arbitrary rows
```

---

### 8. Aggregation

Aggregate functions are called with the `.` dot-operator, like all other operators.

An aggregate function applied to a table returns a **scalar**:

```nql
-- total number of products (standalone scalar query)
total: product.count()

-- in a projection:
order[number = 123]{
    number,
    item_count: .product.count(),
    total_value: .product.sum(price * quantity)
}
```

Standard aggregate functions: `count`, `sum`, `avg`, `min`, `max`.

**Aggregate on a filtered relation:**

```nql
order[number = 123]{
    cheap_item_count: .product[price < 10].count()
}
```

---

### 9. Grouping

`group_by` produces a table where each row has the key fields plus a `value` field containing the group's non-key fields:

```nql
order{
    products: .product{name, price, cheap: price < 10}
        .group_by(cheap)
}
-- result: { products: [ { cheap: true,  value: [...] },
--                       { cheap: false, value: [...] } ] }
```

A projection on the result performs aggregation using `value`:

```nql
order{
    products: .product{name, price, quantity, cheap: price < 10}
        .group_by(cheap){
            cheap,
            count: value.count(),
            total: value.sum(price * quantity)
        }
}
-- result: { products: [ { cheap: true, count: 3, total: 8.50 },
--                       { cheap: false, count: 1, total: 24.99 } ] }
```

**Top-level grouping:**

```nql
order{date: created::date}
    .group_by(date){
        date,
        order_count: value.count()
    }
```

---

### 10. Flatten

`.flatten(field)` unnests a named nested-table field, producing a flat unordered `struct(...)[]`. Each inner row inherits the outer row's remaining fields — lateral join semantics.

Annotate each row with a group-level aggregate, then flatten back to a flat table:

```nql
order{
    products: .product{name, price, cheap: price < 10}
        .group_by(cheap){
            cheap,
            group_count: value.count(),
            value
        }
        .flatten(value)
}
-- struct(cheap: bool, group_count: int, name: text, price: float)[]
-- every product row carries its group's count
```

This is the `group_by` equivalent of a SQL window function — annotate rows with group-level values without collapsing them.

`group_by(...).flatten(value)` without a projection in between is a no-op: it groups rows and immediately ungroups them, returning the original rows as a plain unordered `struct(...)[]`. This can be useful deliberately — for example, to strip ordering from an ordered `struct(...)[]`.

---

### 11. Recursive Traversal

`successor` is a one-to-one relationship, so the step yields a `struct` and the result is a flat ordered `struct(...)[]` of product nodes:

```nql
product[name = "v1"][0].recurse({.successor})
-- ordered struct(name: text, price: float, ...)[]
```

If the relationship were one-to-many (step yields `struct(...)[]`), the result has a `value` field per epoch; use `.flatten()` to get a flat unordered list:

```nql
product[name = "v1"][0].recurse({.successors}).flatten(value)
-- struct(name: text, price: float, ...)[]
```

With depth annotation — narrow `distinct:` so the computed `depth` field doesn't make every row unique under `{*}` and break cycle detection:

```nql
product[name = "v1"][0]{*, depth: 0}
    .recurse({.successor{*, depth: depth + 1}}, distinct: {name})
```

Filter the step — only follow successors under a price threshold:

```nql
product[name = "v1"][0].recurse({.successor[price < 100]}, distinct: {name})
```

DFS post-order traversal:

```nql
product[name = "v1"][0].recurse({.successor}, traversal: dfs_post, distinct: {name})
```

Starting from a table — all rows treated as the first level, traversals merged:

```nql
product[discontinued = false].recurse({.successor}, distinct: {name})
```

---

### 12. Window Functions (Per-Row Annotation)

`.rank()`, `.prefix()`, and similar per-row operators are available when projecting an ordered `struct(...)[]`. Each row's position in the ordering is known, so these functions can reference it without any grouping step. Use `*` to re-emit all original fields alongside the computed annotation.

**Rank** — annotate each order with its recency rank within that customer:

```nql
customer{
    name,
    orders: .order{number, created}.order_by(created desc){
        recency_rank: .rank(),
        *
    }
}
```

Equivalent to SQL `RANK() OVER (PARTITION BY customer ORDER BY created DESC)`, but naturally nested rather than flat.

**Running total** — cumulative order value per customer:

```nql
customer{
    name,
    orders: .order{number, created, total}.order_by(created){
        running_total: .prefix(total).sum(),
        *
    }
}
```

---

## Part III — Complex Examples

Schema used throughout:

```sql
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

```nql
customer{
    name,
    order_count:    .order.count(),
    items_total:    .order.flatten(.order_item).sum(price * quantity),
    shipping_total: .order.flatten(.shipment).sum(cost)
}
```

Each relationship is a separate correlated sub-scan. `.order.flatten(.order_item)` and `.order.flatten(.shipment)` are evaluated independently — items and shipments never fan out against each other, so no double-counting is possible.

`.order.flatten(.order_item)` desugars to `.order{*, _order_item: .order_item}.flatten(_order_item)` — a flat `struct(...)[]` of every `(order, order_item)` pair for the customer.

**SQL — naive (wrong):**

```sql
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

```sql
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
