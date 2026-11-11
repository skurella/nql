# Language evolution: dot, pipe, `it`

Status: **draft, design discussion in progress.** Nothing here is
implemented. Implementation planning starts only after the design has
converged.

Each section is tagged:

- **Agreed** — settled in discussion.
- **Leaning** — a preferred direction, still open to challenge.
- **Open** — no preferred answer yet.
- **Deferred** / **Punted** — deliberately not decided now.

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

### Paths are right-associative (Agreed)

Every step after a `.` runs inside the element. `a.b[p].c` means
`a.(b[p].(c))`; parentheses end the path.

```
customers.orders.total        // customers.(orders.(total))
customers.orders[0]           // first order of each customer
(customers.orders)[0]         // the first customer's orders
customers.orders[total > 100] // filters each customer's orders
customers.(count(orders))     // one count per customer
```

Each step is therefore a one-level map, and filter and index bind to
the step they follow. A later step can see the fields of every earlier
element on the path, so `orders.items.(price * discount)` works when
`discount` is an order field.

### `.` on nullable values (Agreed)

`x.e` on a `T?` evaluates `e` only when `x` is present, and the result
is nullable. This is the same shape as mapping over a list of zero or
one elements, with one difference: nullability does not nest, so a
nullable step inside a nullable step yields `T?`, not `T??`.

```
address.city                 // text? if address is struct?
address.country.code         // text? even if both steps are nullable
address.city ?? "unknown"    // text
```

Details (aggregates and filters over nullable values, `.` from a null
struct to a list field) belong to the parked nullability design.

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
{paid: orders[status = "paid"]}.(paid[total > avg(paid.total) ?? 0])
```

`{name: expr}.(body)` is the general `let`. It works anywhere an
expression does and takes several bindings.

This replaces the spec's frame labels and qualified lookup (`T as name`,
`combined.all_time_best`), and the table name as an implicit label.
Lambdas are wanted eventually but deliberately not now. A binding
keyword can be added later without breaking anything.

Dependency: this relies on hidden fields, so that design (out of scope
here) is load-bearing for it. A hidden field is visible to its siblings
and to everything nested inside them; it is only absent from the
struct's output.

Known cost — silent capture. Inside a per-row scope the element's
fields win, so a correlated filter can compare a row with itself:

```
customers.{name, theirs: orders[customer_id = id]}   // `id` is the order's id
customers.{_c: it, name, theirs: orders[customer_id = _c.id]}   // intended
```

This type-checks and returns wrong data. Named binders
(`orders[o => ...]`) would make the mistake less likely and shorten
bindings inside predicates; they are deferred to the lambda design.

## Consequences

### Projection is not a primitive (Agreed)

`a.{b, c}` is `.` applied to a struct literal. The grammar's separate
projection-item and struct-item rules merge. In scope terms: `.` pushes
an input frame; a struct literal pushes a growing output frame.

A bare name item `{x}` is `{x: x}`: it resolves like any other name,
walking siblings, the input frame and outer frames. Only `*` is
structural and expands the nearest input frame.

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

### Per-row parameters (Deferred)

Some parameters are evaluated in the scope of the subject's elements,
with `it` bound to the element: the key of `group` and the key of
`sort`. Aggregates have none; `.( )` does that job. Not every parameter
is per-row.

These are lambdas in disguise: an expression in such a position is an
implicit function of the element. How signatures declare them is
decided together with lambdas.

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

Relation to skurella/nql#4. That PR gives the same results but states
the rule differently: types there carry the full axis stack from the
root, so an aggregate must be told its enclosing context `K` and folds
only the axes beneath it. In this model a name inside a per-row scope
already has its per-element type, so there is no `K`: the aggregate
folds every list level of the value it is given, and `.` supplies the
per-row repetition. The PR's implementation can stay as the way the
planner encodes "inside a map"; `K` stops being a language rule.

Carried over unchanged: an aggregate needs at least one list level, so
`sum(sum(x))` and `count(5)` stay errors.

Changed: `courses.{n: count(students)}` becomes valid (see "Outer names
denote whole values"), and the PR's docs examples that use path
broadcasting are rewritten.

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
max(customers.(collate(name, "de")))        // composes without max knowing collations
```

Whether the last line can be written `max(collate(customers.name,
"de"))` depends on the broadcasting decision below.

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

### Scalar lifting (Agreed)

A scalar function or operator given exactly one list argument maps over
it, through every list level. Two list arguments are a type error.

```
max(collate(customers.name, "de"))
sum(orders.items.price * 1.2)
students.cohort >= 2024           // list of booleans
```

This is the rule null propagation already uses (scalar operations lift
over `T?`), extended to lists. It mirrors aggregates: scalar functions
lift through every level, reducers fold every level. Every function is
therefore one of three kinds: scalar (lifts), reducer (folds), or list
function (takes the list as it is).

Accepted costs: `=` on a list is pointwise, so comparing two lists
needs a function; `nums * 2` and `nums.(it * 2)` are two spellings of
one map; and `orders.{d: total - orders.total}` is a list per row
rather than a type error.

### Pointwise operations between two lists (Agreed: not now)

Today the language allows arithmetic between two lists
(`items.count * items.price`), and gives a table mentioned inside a
projection over that same table the meaning "this row's value":

```
courses.lectures{week, course_title: courses.title}   // today: the lecture's own course
```

Both go away.

- **A table mentioned inside a projection over itself is the whole
  table.** This follows from "Outer names denote whole values" and is
  permanent: the two readings cannot coexist, and reintroducing the old
  one later would change the result of existing queries. The example
  above needs a named value until binders exist:
  `courses.({_course: title}.(lectures.{week, course_title: _course}))`.
- **Arithmetic between two lists is a type error.** Write
  `items.(count * price)`. It may be allowed later in the cases where
  the type checker can prove both lists have the same length and order
  (for example both read from the same list with nothing filtered in
  between). Adding that later is safe, because it only makes queries
  that were errors start working. It will be reconsidered together
  with `zip` and ordering.

Also given up:

- Window functions written as functions of a whole column inside a row
  (`results{rank: rank(results.grade)}`). This is consistent with the
  dot/pipe split: a projection over one result should not be able to
  see that result's position among the others. Windows will be
  redesigned later as whole-list operations used through the pipe.
- Recombining a struct of lists into a list of structs without `zip`.

`zip`, for combining parallel lists explicitly, is punted together with
ordering.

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

## Plan and execution (Leaning)

The surface semantics and the plan representation are separable. The
language becomes lexical and per-element; the LQP can stay the
single-tier columnar DAG it is today, with cardinality axes and
`LiftNode`. Axes stop being part of user-facing types and become a
property the LQP builder assigns.

Lowering:

- `x.(e)` over a list at axes `K ++ (A)` evaluates `e` as column nodes
  at `K ++ (A)`. Element fields are `FieldAccessNode`s on `x`.
- A name from an enclosing element frame is at a prefix of the current
  axes and is lifted by repetition, as today.
- Any other outer name is the whole value: a `LiftNode` repeats it
  under the current axes with fresh inner axes. This replaces
  catalog-shared alignment, the longest-common-prefix fit rule, and
  the planned `as` / `nest` opt-ins.
- An aggregate folds the axes beneath the current context. This is the
  `K` of skurella/nql#4, now computed by the builder.
- Capturing `it` costs nothing: `_e.department` is the same node as
  `department`.

What stays cheap in this plan shape:

- A computation that does not depend on the current row, such as
  `sum(orders.total)` inside a projection over orders, is one shared
  node and is evaluated once.
- Two per-element steps in a row over the same list
  (`orders.{net: total - tax}.{rounded: round(net)}`) do not build an
  intermediate list; the second step reads the column the first one
  produced.
- Operators never need a runtime check that their two inputs line up,
  because the builder only ever pairs columns from the same list.

What becomes important: a correlated reference to a whole list
(`employees[department = _e.department]`, every join while
relationships are punted) lowers literally to a lift that materialises
n × m rows before filtering. The same shape exists in today's design
(the equijoin example in `cardinality.md`), but it is now the ordinary
way to write a join, so recognising filter-over-lift as a hash join
becomes the optimizer's first real job.

Not needed yet: an explicit map/apply node with bound variables. It
becomes relevant with first-class lambdas or per-row recursion.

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

## Open discussion topics

Active:

1. **Filter versus index.** `xs[e]` is a filter when `e` is boolean and
   an index when it is an integer. Open detail: the predicate is
   evaluated per element and the index once, so an integer expression
   that depends on the element (`nums[it]`, `orders[count]` where
   `count` is a field) needs a rule; proposed: a type error.
2. **Compound sort keys.** A list is heterogeneous
   (`[date, desc(volume)]`); a struct, as in `group`, is an
   alternative.
3. **Typing `group`.** Splicing key fields next to `value` is not
   expressible as an ordinary generic signature, so `group` is a
   built-in special form unless struct spread or row types are added.

Deferred to the lambda design:

4. **Per-row parameter declaration.**
5. **Named binders** (`orders[o => ...]`) and the silent-capture hazard
   under "Naming values".
6. **Relationships.**

Punted:

7. **Ordering and `zip`**, and pointwise operations between two lists.
   Whether lists are ordered, bag versus list,
   order of `group` output, stability of `sort`.
8. **Window functions** (`rank`, running totals). To be redesigned as
   whole-list operations used through the pipe; depends on ordering.
9. **Nullability**, including `??` and how aggregates and filters
    treat nullable values.
10. **Hidden fields**: notation, and whether they take part in
    equality, `distinct` and `*`.
11. **Plan representation.** See "Plan and execution"; the remaining
    question is when decorrelation is needed.
