# Language evolution: dot, pipe, `it`

Status: **design discussion converged; awaiting review.** Nothing here
is implemented. Implementation planning starts from this document once
it is accepted.

Each section is tagged:

- **Agreed** — settled in discussion.
- **Leaning** — a preferred direction, still open to challenge.
- **Deferred** — to be decided together with a named later design.
- **Punted** / **Parked** — deliberately not decided now.

Tagged unions and hidden fields (fields left out of a struct's output,
written `_name` in earlier notes) are deliberately out of scope for
this document.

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
`e` is evaluated once per element and the result is a list. When `x`
is itself a dotted path such as `customers.orders`, whatever follows
it (`.{ }`, `.( )` or a bracket) is applied to each customer's orders
separately, and a name step reaches through every list level; "Nested
lists" below gives the exact rule. `e` is one of:

| Form      | Example                         | Result per element |
|-----------|---------------------------------|--------------------|
| name      | `orders.status`                 | the field          |
| `{ ... }` | `orders.{status, total}`        | a struct           |
| `( ... )` | `customers.(count(orders))`     | any value          |

`.` never operates on the list as a whole. There are no methods:
`orders.count()` is a syntax error, because `orders.count` is a field
lookup and a field cannot be called.

A name step is a field lookup on the element and nothing else:
`customers.orders.name` is an error if orders have no `name`, even
though customers do. Only `{ }` and `( )` steps resolve names through
the surrounding scopes.

Paths do not flatten: `customers.orders.total` is a list of lists.

### Nested lists (Agreed)

`customers.orders` is a list of lists. Read it as "the orders of each
customer". Sample data:

```
customers = [
    {name: "Ann", orders: [{id: 1, total: 50}, {id: 2, total: 150}]},
    {name: "Bob", orders: [{id: 3, total: 200}]},
]
arr = [[1, 2], [3]]
```

`o1`, `o2`, `o3` below are the orders with those ids.

**The rule.** A chain is a starting expression followed by any number
of steps: name steps (`.b`), `.{ }`, `.( )` and `[ ]`. The start can be
any expression (a name, `it`, a function call, something in
parentheses) and is looked up in the ordinary scope; the names after
it are field lookups. A chain is a single operand: it ends at a binary
operator, a `|`, a comma, or the closing bracket of whatever encloses
it. For every name step `b`:

```
a.b<rest>   means   a.(b<rest>)
```

where `a` is everything before the step and `<rest>` is everything
after it up to the end of the chain (possibly nothing). The rewriting
is applied to the leftmost name step first, then again inside the
parentheses it produced. Those parentheses differ from written ones in
two ways, because `b` is a name step: `b` is looked up as a field of
the element and nowhere else, and when `a` holds lists inside lists
the body runs once for each struct at the bottom, not once for each
element of the outer list. So each step after a name step acts on the
result of the step before it, separately inside each enclosing
element: `.{ }` and `.( )` run once per element of that result (once
if it is a single struct), and `[ ]` filters or indexes it.

```
customers.orders.{id, who: name}

for each customer c in customers:
    for each order o in c.orders:
        produce {id: o.id, who: c.name}     // `name` is found on the customer

=> [[{id: 1, who: "Ann"}, {id: 2, who: "Ann"}], [{id: 3, who: "Bob"}]]
```

```
customers.orders[total > 100].{id}

for each customer c in customers:
    current = c.orders
    current = [o for o in current if o.total > 100]     // [ ] acts on current
    current = [{id: o.id} for o in current]             // { } acts on current
    produce current

=> [[{id: 2}], [{id: 3}]]
```

What follows from the rewriting:

- Every element a name step passes through contributes its fields to
  what later braces, parentheses and brackets can see,
  innermost first, whether it is a list element or a single struct
  (`customer.address.{city, name}` can see the customer's `name`).
- After a `{ }` or `( )` step, the loop stands on that step's result.
  In `orders.{net: total - tax}.{total}` the second braces see `net`
  only, so `total` is an error. Enclosing elements stay visible: in
  `customers.orders.{id}.{id, who: name}` the customer's `name` is
  still found.
- A bracket does not end the path.
  `customers.orders[0].{id, who: name}` takes the first order of each
  customer and still finds the customer's `name`.

A nested list that did not come from a path has no enclosing elements.
Steps apply to it as it is: braces and parentheses loop over its outer
list, and a bracket filters or indexes its outer list.

```
arr.(count(it))

for each element x in arr:      // x is [1, 2], then [3]
    produce count(x)

=> [2, 1]
```

A plain name step (`.total`) reads a field and reaches the structs
through any number of list levels, so `customers.orders.total` and
`(customers.orders).total` are both `[[50, 150], [200]]`. What follows
such a step still runs inside each struct it reached:
`(customers.orders).items[0]` is the first item of each order.

| Query | Result |
|---|---|
| `customers[0]` | Ann's record |
| `customers[0].orders` | `[o1, o2]` (the first customer's orders) |
| `customers[0].orders[0]` | `o1` |
| `customers.orders[0]` | `[o1, o3]` (the first order of each customer) |
| `(customers.orders)[0]` | `[o1, o2]` (the first customer's orders) |
| `customers.(orders)[0]` | `[o1, o2]`: a written `.( )` is not a name step, so the bracket applies to its whole result |
| `customers.orders[total > 100]` | `[[o2], [o3]]` |
| `customers.orders[total > 100].total` | `[[150], [200]]` |
| `sum(customers.orders[total > 100].total)` | `350` |
| `customers.orders[count(it) > 1]` | error: `it` is one order; write `customers[count(orders) > 1].orders` |
| `customers[count(orders) > 1].name` | `["Ann"]` |
| `customers.orders.total[0]` | error: the bracket applies to `total` inside each order, a number; write `customers.orders[0].total` (`[50, 200]`), or `(customers.orders.total)[0]` for the first customer's totals |
| `customers.orders.{id}` | `[[{id: 1}, {id: 2}], [{id: 3}]]` |
| `customers.orders.{id}[0]` | `[{id: 1}, {id: 3}]` |
| `customers.orders.(total * 2)` | `[[100, 300], [400]]` |
| `orders.items.(price * discount)` | works; `discount` is the order's |
| `customers.(count(orders))` | `[2, 1]` |
| `customers.orders.(count(it))` | error: `it` is one order |
| `arr.(count(it))` | `[2, 1]` |
| `arr[count(it) > 1]` | `[[1, 2]]` |
| `(customers.orders).(count(it))` | `[2, 1]` |
| `(customers.orders).{id}` | error: the elements are lists |

Consequences:

- **A path is more than its value.** Parentheses, a pipe, a name bound
  to the value, or a function result all hand over a plain nested list
  with the enclosing elements forgotten. For braces and parentheses
  the plain form is nearly always an error: `customers.orders.{id}`
  works; `(customers.orders).{id}` and `customers.orders | it.{id}` do
  not, and the fix is to nest: `customers.(orders.{id})`. For an index
  both forms are valid and differ silently: `customers.orders[0]` is
  the first order of each customer, `(customers.orders)[0]` is the
  first customer's orders. The same can happen with a `.( )` step when a
  field is itself a list of lists: if `a.b` is one, `a.b.(count(it))`
  counts each inner list and `(a.b).(count(it))` counts everything
  under each `a`.
- **Steps follow the path; functions do not.** A function receives a
  finished value, so `sort(customers.orders, by: total)` sees the
  whole nested list and is an error. Write
  `customers.(sort(orders, by: total))`.
- **More names are in scope**, which widens the silent-capture hazard
  recorded under "Naming values": a field that is missing on the order
  is silently found on the customer.

Rejected:

- Braces looping over the outer list only in every case (makes
  `customers.orders.{id}` an error).
- Steps always descending to the innermost elements (makes
  `arr.(count(it))` an error, so an inner list can never be handled as
  a unit).
- Brackets applying to the whole value on their left regardless of the
  path (makes `customers.orders[total > 100]` an error, needs a second
  rule beside the one for braces, and loses the customer in
  `customers.orders[0].{id, who: name}`).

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

`it` is the thing the innermost loop is standing on: inside `x.e` the
current element of `x` (or `x` itself when `x` is not a list), and
after a multi-step path the element the path arrived at. Inside a
bracket it is the element being tested. It is bound whether or not the
element is a struct:

```
nums.(it * 2)
nums.{value: it, doubled: it * 2}
orders.{order: it, n: count(items)}
```

`it` is a reserved word. The innermost binding wins.

Once named binders exist (deferred to the lambda design), `it` stops
being a construct of its own. The body of a `.{ }` or `.( )` step, a
bracket predicate, a per-row argument or the right side of a pipe,
when written without `name =>`, behaves as if written `it => ...`, so
`it` is the default parameter name of the one binding mechanism.
Whether a named binder still opens the element's fields is left to
the lambda design.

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
- `it` shadows: in `customers.(orders | count(it))` the customer as a
  whole is not reachable inside the pipe, although its fields still
  resolve by name. See "Naming values" below.
- Per-row arguments also bind `it` (see below), so a pipe into a call
  with a per-row argument, such as `nums | sort(it, by: desc(it))`,
  contains two different `it`s. The prefix form avoids this.

### Naming values (Agreed)

There is no binding construct (`as`, lambdas, outer-scope operators).
A value is named by putting it in a struct field, and `it` can be
captured that way. Such a field is an ordinary field and appears in the
output. A notation for fields that are left out of the output is
punted; it is a convenience, not part of the model.

The examples in this section, and the join examples later, use flat
top-level tables: `employees`, `customers` with an `id`, and `orders`
with a `customer_id`, unlike the nested sample data above.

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

1. path steps, function calls and postfix `[ ]`
2. unary `-`, `not`
3. `*`, `/`, `%`
4. `+`, `-`
5. comparison
6. `and`
7. `or`
8. `??`
9. `|`

Binary operators associate to the left. So `a.b | f(it) + 1` is
`(a.b) | (f(it) + 1)`, and a default inside a comparison needs
parentheses: `total > (avg(xs) ?? 0)`. As in today's grammar, `not`
binds tighter than comparison, so `not status = "paid"` needs
parentheses around the comparison. `%` is new. The spelling and
precedence of `??` are settled here; its typing belongs to the parked
nullability design, as do `::` and postfix `!`.

## Consequences

### Projection is not a primitive (Agreed)

`a.{b, c}` is `.` applied to a struct literal. The grammar's separate
projection-item and struct-item rules merge. In scope terms: a path
pushes one input frame for each element its loops stand on, innermost
last; a struct literal pushes a growing output frame.

A bare name item `{x}` is `{x: x}`: it resolves like any other name,
walking siblings, the input frames and outer frames. Only `*` is
structural: it expands the innermost input frame (the order in
`customers.orders.{*}`), skipping names the struct already has, as
today.

The old dotless form `a{b, c}` goes away.

### Keyless items (Agreed)

An item with no `name:` must be a dotted path, optionally ending in a
`{ }` step, and takes the name of its last name step:

```
customers.{
    name,
    orders.{status, total: sum(items.(count * price))}   // field "orders"
}
```

Anything else (a bracket, parentheses, a function call, `it`) needs an
explicit name.

### Filter and index (Agreed)

`xs[e]` stays dotless: it produces a new value from the list as a
whole, and only a filter's predicate is per-element. After a path, the
list in question is whatever the preceding steps produced inside each
enclosing element, not the whole nested value (see "Nested lists").

- `e` boolean: a filter. The predicate is evaluated once per element.
  It sees the element's fields and `it`, then the fields of the
  elements the path passed through, innermost first, then outer names:
  `orders[status = "paid"]`, `nums[it > 2]`,
  `orders[customer_id = c.id]`,
  `customers.orders[total > 100 and name = "Ann"]`.
- `e` integer: an index. It is checked in the same scope as a
  predicate, and it must not depend on the element being indexed;
  `nums[it]` is a type error. It may depend on enclosing elements:
  `customers.orders[count(orders) - 1]` is each customer's last order.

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

### Per-row parameters (Agreed; declaration deferred)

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

Relation to skurella/nql#4. That PR states the rule differently:
types there carry the full axis stack from the root, so an aggregate
must be told its enclosing context `K` and folds only the axes beneath
it. In this model a name inside a per-row scope already has its
per-element type, so there is no `K`: the aggregate folds every list
level of the value it is given, and `.` supplies the per-row
repetition. The PR's multi-level fold in the executor can be reused;
its rule for choosing which levels to fold must be replaced (see "Plan
and execution").

Carried over unchanged: an aggregate needs at least one list level, so
`sum(sum(x))` and `count(5)` stay errors.

Changed relative to the PR:

- Aggregating the list being iterated, or a list owned by an enclosing
  element, from inside its own rows becomes valid (see "Outer names
  denote whole values"); the PR rejects those.
- A query that is valid in both gives a different result:
  `courses{n: count(courses.lectures)}` is 3 for each course in the
  PR, because the inner `courses` is read as "this course". Here
  `courses.{n: count(courses.lectures)}` is 9 for every course,
  because the inner `courses` is the whole table.
- The PR's documentation examples that multiply two lists
  (`sum(T.price * T.quantity)`) become type errors and are written
  `sum(T.(price * quantity))`.

`any` and `all` are boolean reducers of the same kind:
`orders[any(items.price > 10)]`,
`customers[all(orders.total > 100)]`. On an empty list `any` is false
and `all` is true.

Depth is part of each operator's own definition, not of the syntax. A
future operator that treats lists as elements (for example counting
distinct tag sets) can declare that.

### Ordering via value wrappers (Agreed)

Direction and collation are functions that return a value whose type
orders differently. `sort` only sorts by its keys' natural order.

```
sort(nums)                                  // key defaults to the element
sort(sales, by: date)
sort(sales, by: desc(date))                 // `desc` reverses the order of its argument
max(customers.(collate(name, "de")))        // composes without max knowing collations
```

`sort` takes its key as a named per-row argument `by:`, like `group`.
Omitting it sorts by the element itself. Compound keys are punted.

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

### List literals (Agreed)

To be added later: `[1, 2, 3]` as an atom. It does not clash with the postfix filter. A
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

### Pointwise operations between two lists (Agreed)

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
  The name is needed because lectures have their own `title`, which
  hides the course's; were the names different,
  `courses.lectures.{week, course_title: title}` would do.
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
  `group(xs, by: {k}).(value.{*, n: count(value)})`, then join the
  resulting list of lists into one list.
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
- An aggregate folds every axis of its operand beyond the deepest
  element scope that the operand depends on, and the result is then
  repeated down to the current row. This is not the same as "the axes
  beneath the current context" in skurella/nql#4. In
  `customers.orders[total > (avg(orders.total) ?? 0)]` the operand
  has the same axes as the context and the fold must still happen per
  customer. In `customers.{c: it, n: count(orders[customer_id = c.id])}`
  with a flat `orders` table, the filtered list depends on the
  customer, so the count is per customer although `orders` is a
  top-level name.
- A path lowers through its rewriting: `a.b<rest>` is built as
  `a.(b<rest>)`, whether `<rest>` is a name, braces, parentheses or a
  bracket. A value in parentheses, through a pipe or under a name
  is a plain value whose list levels are relative to where it is used.
- `it` is the input producer at the current axis, with no field
  access. The pipe is a shared edge and needs no node.
- A bracket after a path filters the axis of the list it applies to
  and keeps the outer axes, which is what today's `FilterNode` does
  when that axis is the innermost one. Its predicate must also read
  fields of enclosing elements
  (`courses.lectures[staff_name = "Mead"]`), which needs the per-frame
  producers above; today that is spelled
  `courses.lectures[courses.staff_name = "Mead"]`, which becomes a
  type error. A bracket on a value with list levels below the one it
  applies to (`arr[count(it) > 1]`, `(customers.orders)[0]`) needs a
  node that filters or indexes a non-innermost axis and carries the
  inner lists along. Indexing does not exist at all today.
- `group` needs key expressions and whole elements in `value`;
  `GroupByNode` takes field names and strips the key fields. `sort`
  has no node. Arithmetic between two lists runs today and must
  become an annotation error.
- The longest-common-prefix fit rule is still needed to place sibling
  nested lists (`courses.lectures.{week, rooms: labs.room}`). It no
  longer decides what a name means. Catalog-shared alignment and the
  planned `as` / `nest` opt-ins go away.

Costs that only an optimizer removes:

- Two per-element steps in a row over one list build an intermediate
  list.
- A helper field such as `e: it` is carried through every later step
  unless a step drops it.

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

Evaluation order is unspecified, as in SQL. The plan evaluates whole
columns and row-independent parts up front, so `and`, `or` and `??` do
not promise to skip their right side: a guard such as
`cohort > 2024 and 10 / (cohort - 2024) > 1` may still divide by zero.
To be revisited if a conditional or `error(...)` is added.

Suggested for the implementation plan: a small reference evaluator
that runs the language per element with an environment, extending the
model in `docs/scope.md`, against which every plan is tested.

Not needed yet: an explicit map/apply node with bound variables.

## Before / after

| Today                                  | Proposed                                  |
|----------------------------------------|-------------------------------------------|
| `customers{name}`                      | `customers.{name}`                        |
| `orders.group_by(status)`              | `group(orders, by: {status})`             |
| `T.order_by(price desc)`               | `sort(T, by: desc(price))`                |
| `sum(items.count * items.price)`       | `sum(items.(count * price))`              |
| `customers{n: orders.count()}`         | `customers.{n: count(orders)}`            |
| `courses.lectures[week > 1]{title}`    | `courses.lectures[week > 1].{title}`      |
| `courses.lectures[courses.staff_name = "Mead"]` | `courses.lectures[staff_name = "Mead"]` |
| `courses.lectures.group_by(week)`      | `courses.(group(lectures, by: {week}))`   |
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

Nothing is blocking. Minor, to settle when they come up:

1. **Typing `group`.** Splicing key fields next to `value` is not
   expressible as an ordinary generic signature, so `group` is a
   built-in special form unless struct spread or row types are added.
2. **Ordering wrappers in results.** What `max(collate(name, "de"))`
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
- Named binders (`orders[o => ...]`); a body written without a binder
  then means `it => body`.

Punted or parked:

- Relationships; expected to be revisited with lambdas.
- Compound sort keys.
- Ordering and `zip`, and pointwise operations between two lists.
  `customers.orders[0]` and `sort` presuppose an answer.
- Window functions, and new forms for `recurse` and `prefix`.
- Nullability: the typing of `??`, `has_value` and `!` (including on
  lists), and how aggregates and filters treat nullable values.
- Hidden fields. Until then, helper fields are ordinary fields and
  appear in the output.

Not addressed by this document, and unchanged until they are:

- The result of an out-of-range index (which `customers.orders[0]`
  hits for every customer with no orders), slices (`[:n]`, `[n:]`,
  `[n:m]`) and negative indices.
- `union` / `union all`, and the `table` / `ordered_table` distinction.
  This document says "list" for both; "table" means a top-level list
  of structs.
- The arguments of `flatten` and `distinct`.
- `*` when the element is not a struct.

Superseded if this lands:

- `docs/query-language.md`: method syntax, dotless projection, the
  `nested{ }` drill form, frame labels and `as`, relationships,
  `order_by`, and `value` as "the non-key fields".
- `docs/scope.md` and `AGENTS.md`: a projection extending scope with
  exactly two frames (now one input frame per loop element); bare
  items and group keys resolving on the input only; a filter requiring
  a struct-typed input.
- `docs/cardinality.md`: catalog-shared alignment, so that a table
  mentioned inside a projection over itself is no longer "this row";
  `as` / `nest` and the two self-join examples; pointwise operators
  between two aligned lists; axes in user-facing types. Repeating an
  enclosing element's field for each inner row stays and still has to
  be built.
