# Language evolution: dot, pipe, `it`

Status: **agreed direction.** This document fixes the mechanics of the
language: what `.`, `[ ]`, `|` and `it` mean, how names resolve, and
how functions treat lists. The behaviour of individual functions
(`group`, the reducers) and smaller syntax rules (naming items that
have no `name:`) are specified in `docs/query-language.md` and are not
repeated here. "Status on `main`" below says which mechanics are
implemented.

Tags: **Agreed** — settled. **Deferred** — to be decided together with
a named later design. **Punted** — deliberately not decided now.

## Motivation

`.` used to do two unrelated jobs. `orders.status` reaches into each
element of `orders`; `orders.group_by(status)` operated on `orders` as
a whole. Once `.` maps over lists, a method after a path is ambiguous:
`customers.orders.count()` could be one count per customer or one
count overall. Separately, lists of non-struct values had no natural
support, although every path such as `customers.name` produces one.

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
though customers do. Only `{ }`, `( )` and `[ ]` resolve names through
the surrounding scopes.

Paths do not flatten: `customers.orders.total` is a list of lists.

A value of an enclosing element is that element's value everywhere
inside it. Anywhere inside `students.{ ... }`, `name` is the current
student's name, including inside a nested expression over a different
list: in `students.{x: results.{n: name}}` (results have no `name`),
every `n` is the current student's name.

`a.{b, c}` is `.` applied to a struct literal; there is no separate
projection construct. A bare item `{x}` is `{x: x}` and resolves like
any other name. `*` expands the innermost element the braces run on
(the order in `customers.orders.{*}`).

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
is nullable. Nullability does not nest: a nullable step inside a
nullable step yields `T?`, not `T??`. The rest of nullability is
punted.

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

Suggested style: prefix for a single call, pipe for chains.

Known costs:

- Chains repeat `it`.
- `it` shadows: in `customers.(orders | count(it))` the customer as a
  whole is not reachable inside the pipe, although its fields still
  resolve by name.
- A pipe into a call with a per-row argument, such as
  `nums | sort(it, by: desc(it))`, contains two different `it`s. The
  prefix form avoids this.

### Filter and index (Agreed)

`xs[e]` is dotless: it produces a new value from the list as a whole,
and only a filter's predicate is per-element. After a path, the list
in question is whatever the preceding steps produced inside each
enclosing element (see "Nested lists").

- `e` boolean: a filter. The predicate is evaluated once per element.
  It sees the element's fields and `it`, then the fields of the
  elements the path passed through, innermost first, then outer names.
- `e` integer: an index. It is checked in the same scope as a
  predicate, and it must not depend on the element being indexed;
  `nums[it]` is a type error. It may depend on enclosing elements:
  `customers.orders[count(orders) - 1]` is each customer's last order.

### Outer names denote whole values (Agreed)

A name that is not a field of the current element or of an element
the path passed through is the whole value it names, the same for
every row. Nothing is aligned implicitly. In particular, a table
mentioned inside a projection over itself is the whole table:

```
orders.{share: total / sum(orders.total)}   // inner `orders` is the full list
courses.{n: count(courses.lectures)}        // all lectures of all courses, for every course
```

This replaces the earlier reading, under which a table mentioned
inside a projection over itself meant "this row's value". The two
readings cannot coexist.

### Naming values (Agreed)

There is no binding construct (`as`, lambdas, outer-scope operators).
A value is named by putting it in a struct field, and `it` can be
captured that way. Such a field is an ordinary field and appears in the
output; hidden fields are punted. `{name: expr}.(body)` is the general
`let`.

These examples use flat top-level tables: `employees`, `customers`
with an `id`, and `orders` with a `customer_id`.

```
// same-table comparison: every field name collides
employees.{
    e: it,
    name,
    better_paid: employees[department = e.department and salary > e.salary].name
}

// a list needed inside its own per-row scope
{paid: orders[status = "paid"]}.(paid[total > (avg(paid.total) ?? 0)])

// a shadowed outer field: lectures have their own `title`
courses.({course: title}.(lectures.{week, course_title: course}))
```

Known costs, expected to shrink once binders exist:

- **Silent capture.** Inside a per-row scope the element's fields win,
  so a correlated filter can compare a row with itself:
  `customers.{name, theirs: orders[customer_id = id]}` reads the
  order's `id`. The intended query is
  `customers.{c: it, name, theirs: orders[customer_id = c.id]}`.
- **The `let` form rebinds `it` and `*`.** In
  `orders.({n: count(items)}.({order: it, n}))`, `it` is the `let`
  struct. Capture the element first:
  `orders.({o: it, n: count(items)}.({order: o, n}))`.

### Operator precedence (Agreed)

Tightest first:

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
parentheses: `total > (avg(xs) ?? 0)`.

## Functions

### Whole-value operations are functions (Agreed)

Everything that was a method is a prefix function taking its subject
as the first argument: `count(x)`, `group(x, ...)`, `sort(x, ...)`.
Function names are not keywords; a field may be called `count`. A
function receives a finished value: `sort(customers.orders, by: total)`
sees the whole nested list (see "Nested lists").

Every function is one of three kinds:

- **Scalar functions and operators lift.** A list passed where a
  non-list value is expected maps over it, through every list level.
  At most one argument per call may be lifted; two are a type error.
  `max(collate(customers.name, "de"))`,
  `students.cohort >= 2024` (a list of booleans).
- **Reducers fold every list level** of their argument:
  `sum(customers.orders.total)` is the grand total,
  `customers.(sum(orders.total))` one total per customer. An argument
  with no list level is an error.
- **List functions take the list as it is**, such as `group` and
  `sort`.

### Per-row arguments (Agreed; declaration deferred)

Some arguments are evaluated once per element of the subject, with
`it` bound to the element and its fields in scope: the key of `group`
(`group(orders, by: {status})`) and of `sort`
(`sort(sales, by: date)`). These are lambdas in disguise; how a
function signature declares them is decided with lambdas.

### Pointwise operations between two lists (Agreed)

Arithmetic between two lists is a type error. Write
`items.(count * price)`, not `items.count * items.price`. It may be
allowed later where the type checker can prove both lists have the
same length and order; that only makes errors start working, so it is
safe to add. It will be reconsidered together with `zip` and ordering.

Also given up: window functions written as functions of a whole column
inside a row (`results.{rank: rank(results.grade)}`). The capability
remains through a self-comparison
(`results.{r: it, rank: count(results[grade > r.grade]) + 1}`).
Windows will be redesigned later as whole-list operations used through
the pipe.

### Ordering via value wrappers (Agreed)

Direction and collation are functions that return a value whose type
orders differently, so `sort` only sorts by its keys' natural order and
reducers compose with them:

```
sort(sales, by: desc(date))
max(collate(customers.name, "de"))
```

## Execution

The language is defined per element. The plan may evaluate whole
columns and row-independent parts up front; evaluation order is
unspecified, as in SQL, so `and`, `or` and `??` do not promise to skip
their right side.

## Status on `main`

Checked on `main` at `56c6f01`.

Implemented:

- `.{ }`, `.( )`, `it`, the pipe, and functions instead of methods.
- Steps after a path acting on each enclosing element's list:
  `courses.lectures[week > 1].{week}` filters each course's lectures.
- Reducers folding every list level: `sum(courses.lectures.week)` and
  `courses.(sum(lectures.week))`.
- Outer names denote whole values: `courses.{n: count(courses.lectures)}`
  gives 9 per course, and `students.{name, x: results.{n: name}}` gives
  each `n` the current student's name.
- Arithmetic between two lists is a type error.
- Indexing, `xs[i]`. Like a filter, a bracket acts on the last axis of
  what is on its left, also after parentheses: `(customers.orders)[0]`
  and `customers.(orders)[0]` are the first order of each customer, not
  the first customer's orders as "Nested lists" says, and
  `customers.orders.total[0]` is the first total of each customer. An
  index out of range is an execution error.

Bugs on `main` (the language already intends this behaviour):

- The enclosing element is not visible from a step after a path:
  `courses.lectures.{week, t: staff_name}` reports `staff_name` as not
  in scope.

Language changes not yet made:

- Slices, `sort`, `??`, list literals and the ordering wrappers do
  not exist yet.

## Deferred and punted

Deferred to the lambda design:

- Named binders (`orders[o => ...]`), with `it` becoming the default
  parameter name.
- How a signature declares per-row arguments.
- Relationships (`.rel`, the leading-dot syntax).

Punted:

- Nullability beyond `.` on a nullable value, including the typing of
  `??`.
- Hidden fields.
- Ordering (list versus bag), `zip`, compound sort keys, out-of-range
  slices.
- Window functions, `recurse`, `prefix`, `union`.
- Tagged unions.
