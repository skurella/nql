# Language evolution: dot, pipe, `it`

Status: **draft, design discussion in progress.** Nothing here is
implemented. Implementation planning starts only after the design has
converged.

Each section is tagged:

- **Agreed** — settled in discussion.
- **Leaning** — a preferred direction, still open to challenge.
- **Open** — no preferred answer yet.

Tagged unions and the implicit-field notation (`_name`) are deliberately
out of scope for this document.

## Motivation

Today `.` does two unrelated jobs. `orders.status` reaches into each
element of `orders`; `orders.group_by(status)` operates on `orders` as a
whole. Once `.` maps over lists, a method after a path is ambiguous:
`customers.orders.count()` could be one count per customer or one count
overall. The spec uses method-style `.` for `order_by`, `flatten`,
`distinct`, `prefix`, `recurse`, `rank`, `or`, `has_value` and every
aggregate, so the problem is not confined to `group_by`.

Separately, lists of non-struct values have no natural support, although
every path such as `customers.name` produces one.

## Core model

Three constructs, each with one meaning.

### `x.e` — evaluate `e` inside `x` (Agreed)

`x.e` opens the scope of `x` and evaluates `e` there. If `x` is a list,
`e` is evaluated once per element and the result is a list. `e` is one
of:

| Form      | Example                         | Result per element |
|-----------|---------------------------------|--------------------|
| name      | `orders.status`                 | the field          |
| `{ ... }` | `orders.{status, total}`        | a struct           |
| `( ... )` | `customers.(count(orders))`     | any value          |

`.` never operates on the list as a whole. There are no methods.

Paths do not flatten: `customers.orders.total` is a list of lists.

### `.` on nullable values (Agreed)

A nullable value behaves like a list of zero or one elements. `x.e` on
a `T?` evaluates `e` only when `x` is present, and the result is
nullable:

```
address.city                 // text? if address is struct?
address.(city ?? "unknown")  // evaluated only when address is present
```

Null propagation through `.` is therefore the same rule as list
mapping, not a separate one.

### `it` — the innermost input (Agreed)

Inside `x.e`, `it` is the current element of `x` (or `x` itself when `x`
is not a list). It is bound whether or not the element is a struct:

```
nums.(it * 2)
nums.{value: it, doubled: it * 2}
orders.{order: it, n: count(items)}
```

`it` is a reserved word. The innermost binding wins.

### `x | e` — bind and evaluate once (Agreed)

`x | e` binds `it` to `x` as a whole and evaluates `e` once. It does not
map and does not open fields. It inserts no hidden argument: call-site
arity always matches the function's signature.

```
count(orders)                     // prefix
orders | count(it)                // pipe; same thing
orders | group(it, by: {status}) | sort(it, by: status)
expr | {a: it.x, b: it.x + it.y}  // anonymous let
```

Both spellings are valid because the pipe is a general operator, not a
calling convention. Suggested style: prefix for a single call, pipe for
chains.

The token is `|`. Union types, when they are designed, will pick their
syntax around it.

Known costs:

- Chains repeat `it`.
- `it` shadows: in `customers.(orders | count(it))` the customer is not
  reachable inside the pipe. See "Naming values" below.
- Per-row arguments also bind `it` (see below), so a pipe into a call
  with a per-row argument, such as `nums | sort(it, by: desc(it))`,
  contains two different `it`s. The prefix form avoids this.

### Naming values (Agreed)

There is no binding construct (`as`, lambdas, outer-scope operators).
A value is named by putting it in a struct field, and `it` can be
captured that way. Hidden fields keep the name out of the output; the
examples use today's `_` prefix.

```
// same-table comparison: every field name collides
employees.{
    _e: it,
    name,
    better_paid: employees[department = _e.department and salary > _e.salary].name
}

// one shadowed field
customers.{
    _customer: name,
    lines: orders.items.{customer: _customer, product: name, quantity}
}

// a list needed inside its own per-row scope
{paid: orders[status = "paid"]}.(paid[total > avg(paid.total)])
```

`{name: expr}.(body)` is the general `let`. It works anywhere an
expression does and takes several bindings.

This replaces the spec's frame labels and qualified lookup (`T as name`,
`combined.all_time_best`), and the table name as an implicit label.
Lambdas are wanted eventually but deliberately not now. A binding
keyword can be added later without breaking anything.

Dependency: this relies on hidden fields, so that design (out of scope
here) is load-bearing for it.

## Consequences

### Projection is not a primitive (Agreed)

`a.{b, c}` is `.` applied to a struct literal. The grammar's separate
projection-item and struct-item rules merge. In scope terms: `.` pushes
an input frame; a struct literal pushes a growing output frame. Bare
names and `*` in a struct literal resolve against the nearest input
frame.

The old dotless form `a{b, c}` goes away.

### Keyless items (Agreed)

An item with no `name:` takes the name of its last named path segment:

```
customers.{
    name,
    orders.{status, total: sum(items.(count * price))}   // field "orders"
}
```

Anything without such a segment needs an explicit name.

### Filter and slice stay dotless (Agreed)

`orders[status = "paid"]` is consistent with the model: the filter
produces a new list as a whole; only its predicate is per-row. For
scalars the predicate frame contains only `it`: `nums[it > 2]`.

### Outer names denote whole values (Agreed)

A name that resolves through an outer frame is the whole value it names,
the same for every row of the inner scope. Nothing is aligned
implicitly.

```
orders.{share: total / sum(orders.total)}   // inner `orders` is the full list
```

skurella/nql#4 rejects the aggregate form of this
(`courses{n: count(students)}`) because its check is based on axis
alignment. That check is relaxed when broadcasting is removed.

### Relationships are punted (Agreed)

Relationships (`.rel`, `create relationship`, the leading-dot syntax)
are out of the language for now. They muddy the core model, and a
better design is expected to come out of the later work on lambdas.
All examples here use plain nested fields.

### No `as` (Agreed)

The only use of `as` in the spec was frame labels, which "Naming
values" replaces. Field renaming is `name: expr` and casts are `::`, so
the language has no `as` at all.

## Functions

### Whole-value operations are functions (Agreed)

Everything that was a method becomes a prefix function taking its
subject as the first argument: `count(x)`, `group(x, ...)`,
`sort(x, ...)`, `flatten(x, ...)`, `distinct(x, ...)`.

Function names are not keywords. A field may be called `count`.

### Per-row parameters (Open)

Some parameters are evaluated in the scope of the subject's elements,
with `it` bound to the element: the key of `group`, the keys of `sort`,
the value expression of an aggregate. This is a property of the
function's signature, not of the pipe. Not every parameter is per-row.
How signatures declare this is undecided.

### Aggregates reduce all list levels (Agreed)

An aggregate flattens its argument:

```
sum(customers.orders.total)       // grand total
customers.(sum(orders.total))     // one total per customer
```

The grain is chosen by where the aggregate stands. Reducing only the
innermost level was rejected (it makes the grand total awkward and
`avg` of `avg` is wrong); requiring explicit `flatten` was rejected as
noise in the common case.

This is the rule implemented in skurella/nql#4 (prefix-only aggregates
that fold every axis beneath the enclosing context), which this design
builds on. Two points where this document goes further than that PR:

- The PR's docs still use path broadcasting
  (`sum(.order.order_item.price * .order.order_item.quantity)`). Here
  that becomes `sum(orders.items.(price * quantity))`.
- The PR rejects an operand that does not sit beneath the enclosing
  context, e.g. `courses{n: count(students)}`. See "Outer names denote
  whole values".

Depth is part of each operator's own definition, not of the syntax. A
future operator that treats lists as elements (for example counting
distinct tag sets) can declare that.

### Ordering via value wrappers (Agreed)

Direction and collation are functions that return a value whose type
orders differently. `sort` only sorts by its keys' natural order.

```
sort(nums)                                  // key defaults to the element
sort(sales, by: date)
sort(sales, by: [date, desc(volume)])       // compound key; exact form open
max(collate(name, "de"))                    // composes without max knowing collations
```

`sort` takes its key as a named per-row argument `by:`, like `group`.
Omitting it sorts by the element itself. A compound key is a list or
tuple of keys; the details (coercion to an ordering type, list vs
tuple) are not settled and not urgent.

## Lists of scalars

Mostly covered by the core model:

| Need              | Spelling                     |
|-------------------|------------------------------|
| map               | `nums.(it * 2)`              |
| filter            | `nums[it > 2]`               |
| lift to structs   | `nums.{value: it}`           |
| aggregate         | `sum(nums)`                  |
| sort              | `sort(nums)`, `sort(nums, by: desc(it))` |
| group             | `group(nums, by: {parity: it % 2})` |

### List literals (Agreed, later)

`[1, 2, 3]` as an atom. It does not clash with the postfix filter. A
membership test (`x in list`) follows naturally.

### Drop implicit broadcasting (Agreed)

Today `items.count * items.price` and `nums * 2` work pointwise, guarded
by alignment tracking. With `.( )` these are `items.(count * price)` and
`nums.(it * 2)`, and pointwise arithmetic on lists becomes a type error.

What is unaffected:

- Two fields of one list: `items.(count * price)`.
- A list against an outer scalar: `orders.(total / customer_total)`;
  the outer name is visible lexically.
- Mixed depths on one path: `orders.(items.(price * discount))` where
  `discount` is an order field.

What suffers:

- **Parallel lists** — data that arrives as a struct of slices
  (`{timestamps: [...], values: [...]}`), and the result of converting
  a table to a struct of slices. These need an explicit
  `zip(a: xs, b: ys)` producing a list of `{a, b}`. This makes the
  struct-of-slices → table conversion explicit instead of implied by
  alignment.
- **Vector arithmetic** — `v1 * v2`, `v * 2`, dot products. Becomes
  `sum(zip(a: v1, b: v2).(a * b))`, or dedicated functions. Maths is
  not a target for the language, so this cost is accepted.
- **Shifted self-comparison** — `values - lag(values)`. Needs `zip` or
  a per-row window function.

All three are covered by a single `zip` primitive. Whether `zip` checks
lengths statically (keeping alignment tracking for that one purpose) or
at runtime is open.

## Grouping

### Shape (Agreed)

```
group(orders, by: {status})
group(orders, by: {status, month: month(created)})
group(nums,   by: {parity: it % 2})
```

`by:` is a per-row parameter: a struct literal evaluated for each
element. It is a function from the element to its grouping key, written
without lambda syntax. Keys are therefore named expressions, not just
bare field names, which is what makes scalar lists groupable.

The result is a list of structs with the key's fields spliced in next
to `value`:

```
group(orders, by: {status, month: month(created)})
    .{status, month, revenue: sum(value.total)}

group(orders, by: {status}).{*, n: count(value)}   // rows: {status, value, n}
```

Consequences of splicing:

- `by:` is always a struct, so a scalar key needs a name
  (`by: {parity: it % 2}`).
- A key field may not be called `value`. Either rename it in `by:`
  (`by: {v: value}`) or nest the key (`by: {key: {value}}`, giving
  rows of `{key: {value}, value}`). There is no argument for renaming
  the group field.
- Nesting the key is also how to get a uniform `{key, value}` result
  on demand; it needs no extra feature.

Rejected: a uniform `{key, value}` result. It never collides and allows
a scalar `by:`, but every key reference becomes `key.status` and raw
output nests the keys.

### `value` holds whole elements (Agreed)

Today `value` holds "the non-key fields". That is only definable when
keys are bare fields: with `by: {month: month(created)}` there is no
field to remove, and scalars have no fields at all.

With whole elements:

- The annotate-then-flatten pattern gets simpler, because rows already
  carry their keys:
  `group(xs, by: {k}).(value.{*, n: count(value)})` then flatten.
- Output returned as-is repeats the key in every nested row. Removing
  it is an ordinary projection (`value.{* except status}`), which
  depends on the deferred `*`-exclusion design. No special opt-in mode
  is proposed.

## Before / after

| Today                                  | Proposed                                  |
|----------------------------------------|-------------------------------------------|
| `customers{name}`                      | `customers.{name}`                        |
| `orders.group_by(status)`              | `group(orders, by: {status})`             |
| `T.order_by(price desc)`               | `sort(T, by: desc(price))`                |
| `sum(items.count * items.price)`       | `sum(items.(count * price))`              |
| `customers{n: orders.count()}`         | `customers.{n: count(orders)}`            |
| `price.or(0)`                          | `price ?? 0` (parked)                     |

## Nullability helpers (Parked)

Method-style helpers cannot stay, and `or(x, 0)` collides with the
boolean keyword. Placeholder direction, to be revisited when
nullability is worked on:

| Today                    | Placeholder              |
|--------------------------|--------------------------|
| `price.or(0)`            | `price ?? 0`             |
| `price!`                 | `price!` (unchanged)     |
| `price.or_error("msg")`  | `price ?? error("msg")`  |
| `price.has_value()`      | `has_value(price)`       |

## Open questions

All deferred; none blocks the core model.

1. **Per-row parameters.** How a function signature declares them.
2. **Compound sort keys.** List vs tuple; coercion to an ordering type.
3. **`zip`.** Static vs runtime length check (lean: runtime first).
