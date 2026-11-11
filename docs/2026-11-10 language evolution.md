# Language evolution: dot, pipe, `it`

Status: **draft, design discussion in progress.** Nothing here is
implemented. Implementation planning starts only after the design has
converged.

Each section is tagged:

- **Agreed** — settled in discussion.
- **Leaning** — a preferred direction, still open to challenge.
- **Open** — no preferred answer yet.
- **Deferred** — to be decided together with a named later design.
- **Punted** / **Parked** — deliberately not decided now.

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

A name step is a field lookup on the element and nothing else:
`customers.orders.name` is an error if orders have no `name`, even
though customers do. Only `{ }` and `( )` steps resolve names through
the surrounding scopes.

Paths do not flatten: `customers.orders.total` is a list of lists.

### Nested lists (Agreed)

`customers.orders` is a list of lists. Dot steps and brackets are
different kinds of operation and are treated separately. Sample data:

```
customers = [
    {name: "Ann", orders: [{id: 1, total: 50}, {id: 2, total: 150}]},
    {name: "Bob", orders: [{id: 3, total: 200}]},
]
arr = [[1, 2], [3]]
```

`o1`, `o2`, `o3` below are the orders with those ids.

**Brackets act on the whole value to their left (Agreed).** `x[...]`
is a whole-list operation, like a function reached through the pipe;
only its predicate is per-element. It filters or indexes `x` itself,
whatever `x` is. Parentheses make no difference.

| Query | Result |
|---|---|
| `customers[0]` | Ann's record |
| `customers.orders[0]` | `[o1, o2]` (the first customer's orders) |
| `customers.(orders[0])` | `[o1, o3]` (the first order of each customer) |
| `customers.(orders[total > 100])` | `[[o2], [o3]]` |
| `customers.orders[total > 100]` | error: the elements are lists and have no `total` |
| `arr[count(it) > 1]` | `[[1, 2]]` |
| `customers[count(orders) > 1].name` | `["Ann"]` |

**Braces and parentheses run once for each thing the dotted names
arrived at (Agreed).** Read `customers.orders` as "the orders of each
customer". The value a path starts from contributes one loop if it is
a list, and each later name that holds a list adds one more. A `.{ }`
or `.( )` step runs inside all of those loops, and can see the fields
of every element the loops are standing on, innermost first.

```
customers.orders.{id, who: name}

for each customer c in customers:
    for each order o in c.orders:
        produce {id: o.id, who: c.name}     // `name` is found on the customer

=> [[{id: 1, who: "Ann"}, {id: 2, who: "Ann"}], [{id: 3, who: "Bob"}]]
```

A nested list that did not come from a path has no such loops; only
its outer list is looped over:

```
arr.(count(it))

for each element x in arr:      // x is [1, 2], then [3]
    produce count(x)

=> [2, 1]
```

A plain name step (`.total`) reads a field and reaches the structs
through any number of list levels, so `customers.orders.total` and
`(customers.orders).total` are both `[[50, 150], [200]]`.

| Query | Result |
|---|---|
| `customers.orders.{id}` | `[[{id: 1}, {id: 2}], [{id: 3}]]` |
| `customers.orders.(total * 2)` | `[[100, 300], [400]]` |
| `orders.items.(price * discount)` | works; `discount` is the order's |
| `customers.(count(orders))` | `[2, 1]` |
| `arr.(count(it))` | `[2, 1]` |
| `customers.orders.(count(it))` | error: `it` is one order |
| `(customers.orders).(count(it))` | `[2, 1]` |
| `(customers.orders).{id}` | error: the elements are lists |

Consequences:

- **A path is more than its value.** Parentheses, a bracket, a pipe, a
  name bound to the value, or a function result all hand over a plain
  nested list with the loops forgotten. A following `.{ }` or `.( )`
  then loops over the outer list only. `customers.orders.{id}` works;
  `(customers.orders).{id}` and `customers.orders | it.{id}` are
  errors. The fix is always to nest: `customers.(orders.{id})`.
- **Braces follow the loops; brackets and functions do not.**
  `customers.orders[total > 100]` and
  `sort(customers.orders, by: total)` see the whole nested list and
  are errors. Write `customers.(orders[total > 100])`.
- **More names are in scope inside the braces**, which widens the
  silent-capture hazard recorded under "Naming values": a field that
  is missing on the order is silently found on the customer.

Rejected: looping over the outer list only in every case (makes
`customers.orders.{id}` an error), and always descending to the
innermost elements (makes `arr.(count(it))` an error, so an inner list
can never be handled as a unit).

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
captured that way. Such a field is an ordinary field and appears in the
output. A notation for fields that are left out of the output is
punted; it is a convenience, not part of the model.

```
// same-table comparison: every field name collides
employees.{
    e: it,
    name,
    better_paid: employees[department = e.department and salary > e.salary].name
}

// one shadowed field
customers.{
    cust: name,
    lines: orders.items.{customer: cust, product: name, quantity}
}

// a list needed inside its own per-row scope
{paid: orders[status = "paid"]}.(paid[total > (avg(paid.total) ?? 0)])
```

`{name: expr}.(body)` is the general `let`. It works anywhere an
expression does and takes several bindings.

This replaces the spec's frame labels and qualified lookup (`T as name`,
`combined.all_time_best`), and the table name as an implicit label.
Lambdas are wanted eventually but deliberately not now. A binding
keyword can be added later without breaking anything.

Known cost — silent capture. Inside a per-row scope the element's
fields win, so a correlated filter can compare a row with itself:

```
customers.{name, theirs: orders[customer_id = id]}   // `id` is the order's id
customers.{c: it, name, theirs: orders[customer_id = c.id]}   // intended
```

This type-checks and returns wrong data. Named binders
(`orders[o => ...]`) would make the mistake less likely and shorten
bindings inside predicates; they are deferred to the lambda design.

Known cost — the `let` form rebinds `it` and `*`. Inside
`{n: count(items)}.( ... )`, `it` is the `let` struct and `*` expands
it, not the element being processed:

```
orders.({n: count(items)}.({order: it, n}))          // `it` is {n: ...}
orders.({o: it, n: count(items)}.({order: o, n}))    // intended
```

Both costs are expected to shrink once binders exist.

### Operator precedence (Agreed)

Tightest first, following C#, JavaScript and Kotlin for `??`:

1. path steps and postfix `[ ]`
2. unary `-`, `not`
3. `*`, `/`
4. `+`, `-`
5. comparison
6. `and`
7. `or`
8. `??`
9. `|`

So `a.b | f(it) + 1` is `(a.b) | (f(it) + 1)`, and a default inside a
comparison needs parentheses: `total > (avg(xs) ?? 0)`.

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

skurella/nql#4 differs here. It rejects an aggregate over the list
being iterated, or over a list owned by an enclosing element, when
written from inside that list's rows
(`students{share: cohort / sum(students.cohort)}`), because its check
is based on axis alignment. Those become valid.

### Relationships (Punted)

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

Relation to skurella/nql#4. That PR gives the same results, with the
exception below, but states the rule differently: types there carry the full axis stack from the
root, so an aggregate must be told its enclosing context `K` and folds
only the axes beneath it. In this model a name inside a per-row scope
already has its per-element type, so there is no `K`: the aggregate
folds every list level of the value it is given, and `.` supplies the
per-row repetition. The PR's implementation can stay as the way the
planner encodes "inside a map"; `K` stops being a language rule.

Carried over unchanged: an aggregate needs at least one list level, so
`sum(sum(x))` and `count(5)` stay errors.

Changed: aggregating the list being iterated, or a list owned by an
enclosing element, from inside its own rows becomes valid (see "Outer
names denote whole values"); the PR rejects those. The PR's docs
examples that use path broadcasting are rewritten.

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

A list passed where a function or operator expects a non-list value
maps over it, through every list level. At most one argument per call
may be lifted this way; two are a type error. Parameters that expect a
list (the right side of a future `x in list`) do not count.

```
max(collate(customers.name, "de"))
sum(orders.items.price * 1.2)
students.cohort >= 2024           // list of booleans
```

This resembles null propagation (scalar operations lift over `T?`),
though the two are not the same rule: two nullable operands are fine,
two lists are not. It mirrors aggregates: scalar functions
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
  `courses.({course: title}.(lectures.{week, course_title: course}))`.
- **Arithmetic between two lists is a type error.** Write
  `items.(count * price)`. It may be allowed later in the cases where
  the type checker can prove both lists have the same length and order
  (for example both read from the same list with nothing filtered in
  between). Adding that later is safe, because it only makes queries
  that were errors start working. It will be reconsidered together
  with `zip` and ordering.

Also given up:

- Window functions written as functions of a whole column inside a row
  (`results{rank: rank(results.grade)}`). The capability remains
  through a self-comparison
  (`results.{r: it, rank: count(results[grade > r.grade]) + 1}`);
  what is given up is the short and efficient spelling. Windows will
  be redesigned later as whole-list operations used through the pipe.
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
language becomes lexical and per-element; the LQP can remain a
single-tier columnar DAG with cardinality axes and `LiftNode`. Axes
stop being part of user-facing types and become a property the LQP
builder assigns. This is a reading of the code and of one review, not
a prototype, and it is a substantial change: cardinality is threaded
through the types, the operator signatures and the annotator, so most
of the planner is touched.

Lowering:

- `x.(e)` over a list evaluates `e` as column nodes at that list's
  axes. Element fields are `FieldAccessNode`s on `x`.
- An outer value keeps its own shape and is repeated only at the
  point where it is combined with something that depends on the
  current row. A computation that does not depend on the row
  (`sum(orders.total)` inside a projection over orders) is therefore
  one node, evaluated once.
- A field of an enclosing element is repeated for each inner row.
  This does not work today: the builder reads every input-frame name
  from the innermost input, so `courses{x: lectures{s: staff_name}}`
  annotates and then fails at execution. It needs one producer node
  per frame.
- A list referenced from inside a map over that same list must be
  repeated under a new axis. Today nothing can do that: the two have
  identical axes, so the value is read as "this row's". The plan needs
  a new node, or a lift that states how many levels it repeats.
- An aggregate folds every axis its operand has beyond the element
  scope in which the operand's name was bound, and the result is then
  repeated down to the current row. This is not the same as "the axes
  beneath the current context" in skurella/nql#4: for
  `customers.orders[total > avg(orders.total)]` the operand has the
  same axes as the context, and the fold must still happen per
  customer.
- The longest-common-prefix fit rule is still needed to place sibling
  nested lists (`courses.lectures.{week, rooms: labs.room}`). It no
  longer decides what a name means. Catalog-shared alignment and the
  planned `as` / `nest` opt-ins go away.

Claims that need an optimizer pass that does not exist yet:

- Two per-element steps in a row over one list not building an
  intermediate list.
- `e.department` and `department` being one node (they are equal
  nodes; sharing needs duplicate elimination), and hidden fields
  holding `it` costing nothing (needs unused-field removal).

Optimizer priorities that follow:

- Removing unused fields, since `e: it`, whole elements in `value`
  and `{*, ...}` carry full rows through every step.
- Joins. A correlated filter over a whole list
  (`employees[department = e.department]`) lowers literally to n × m
  rows before filtering, and with relationships punted it is the
  ordinary way to write a join. The rewrite is a join that returns,
  for each left row, the list of matches (possibly empty), plus the
  common consumers: count or sum of matches, existence tests, and
  the many-to-one lookup `customers[id = o.customer_id][0]`.
- Inequality self-comparisons, such as the rank example above, stay
  quadratic until window functions return.

Open: per-element meaning versus whole-column evaluation. The plan
evaluates whole columns and row-independent parts up front, which
differs from per-element evaluation when something can fail. Today
`students[cohort > 2024 and 10 / (cohort - 2024) > 1]` divides by
zero because `and` computes both sides in full, and
`price ?? error("msg")` would always fail. `and`, `or`, `??` and any
future conditional need a decision.

Suggested for the implementation plan: a small reference evaluator
that runs the language per element with an environment, as
`docs/scope.md` already specifies, against which every plan is tested.

Not needed yet: an explicit map/apply node with bound variables.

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
   an index when it is an integer. An integer that depends on the
   element is a type error.
2. **`any` / `all`.** `orders[items.price > 10]` is a type error (a
   list of booleans), and `count(orders.total > 100)` counts all
   orders. Both want boolean reducers.
3. **Per-element meaning versus whole-column evaluation.** See "Plan
   and execution".
4. **Compound sort keys.** A list is heterogeneous
   (`[date, desc(volume)]`); a struct, as in `group`, is an
   alternative.
5. **Typing `group`.** Splicing key fields next to `value` is not
   expressible as an ordinary generic signature, so `group` is a
   built-in special form unless struct spread or row types are added.
6. **Ordering wrappers in results.** What `max(collate(name, "de"))`
   returns and how to get the text back.

Known costs to keep visible:

- Silent capture in correlated filters, and the `let` form rebinding
  `it` and `*` (both under "Naming values").
- A bare name in `by:` walks outward, so
  `customers.(group(orders, by: {region}))` with `region` a customer
  field puts every order in one group.

Deferred to the lambda design:

- Per-row parameter declaration. The behaviour of `group` and `sort`
  is specified here; only how a signature declares it is deferred.
- Named binders (`orders[o => ...]`).
- Relationships.

Punted or parked:

- Ordering and `zip`, and pointwise operations between two lists.
  `customers.orders[0]` and `sort` presuppose an answer.
- Window functions, and new forms for `recurse` and `prefix`.
- Nullability, including `??` and how aggregates and filters treat
  nullable values.
- Hidden fields. Until then, helper fields are ordinary fields and
  appear in the output.

Superseded if this lands: in `docs/scope.md` and `AGENTS.md`, bare
items and group keys resolving on the input only; in
`docs/cardinality.md`, catalog-shared alignment, the reference-site
lift, and `as` / `nest`.
