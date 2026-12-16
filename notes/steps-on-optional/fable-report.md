# Steps on an optional value: recommended LQP and executor

Report of a Fable subagent, 2026-12-16, on a brief that gave the problem,
#135's mechanism and the owner's ideas as questions. The prototype on this
branch is its recommended design, rebuilt on main after #183: the
`ValueProjectionNode` below became the `ProjectionNode` with `skips_null`. Decisions the owner has taken since are in
`decisions.md` beside this file.

## 1. Recommendation in short

Remove both of #135's nodes. Each step gives null through the node that takes
the optional value as its input, and a body reads the value as `x!` (the
existing `AssertPresentNode`), so a row where the value is null holds error
values, never a null typed present.

Prototype on `origin/main` `8b8e68e`, covering the scope of #135 and #136:

- Same results as #136: every outcome matches on the 355 optional-catalog
  corpus queries of #136 and on 11,282 queries from #136's `querydiff`
  generator (seeds 1–3): value, result type and error message.
- No value contradicts its type: it ran under main's unchanged
  `tests/type_checked_executor.py`, which allows null only where the type is
  optional. #135 had to weaken that check with a "pending skips" analysis.
- Smaller plans. Nodes that exist only for null handling: 294 → 83 on the
  corpus, 13,032 → 158 on the generated queries.

## 2. The representation

A dot `x.body` in enclosing context `K`; three cases for `x`.

**a. `x` is a list in each row of `K`, optional or not.** No node is added. The
body's context takes the list's axis as it is, optional included:
`K ++ (B?,)`. A null list has no rows, and main's `_apply_per_row` already
gives null there for every node, lifts included. The builder change is
deleting `_check_step_input`.

**b. `x` is one value per row of `K`, not optional.** Unchanged.

**c. `x` is one optional value per row of `K`.** The step the body starts with
handles it:

| Step | Node | Change |
| --- | --- | --- |
| `x.f` | `FieldAccessNode(x, f)` on the optional struct | None: it already gives null for a null struct and types the field optional; `rows.f` uses this on main today. |
| `x.{…}` | `ProjectionNode` with `input = x` and output `{…}?` | Null where its input is null. It has an input edge also at cardinality `()`. Its fields are built over `x!`. |
| `x.(e)` | new `ValueProjectionNode(input = x, value = e)` | `value` where `input` is present, null where it is null. `e` is built over `x!`. |
| `xs[p]` on an optional list | `FilterNode` | Null list gives null. Its invariants on main already allow an optional filtered axis. |

- `x!` is an `AssertPresentNode(x, depth = len(K))`, one per value, built only
  if the body reads `it` or a field.
- `ValueProjectionNode` is #135's `restore_null` with the optional value as its
  `input`, built only in case c.
- A `ProjectionNode` skips null exactly when its output struct is optional.
  `rows.{a: f}`, which binds each element as it is, has the same input but a
  struct that is not optional.
- The lift donor in the body stays `x` itself. `LiftNode` is unchanged.

Aggregates, `group` and `flatten` of an optional list (#136's scope) take the
optional list and type their output optional, with no wrapper nodes:
`count(ys)` is `aggregate count %0 : int?`.

Executor: `_project` returns null for a row whose input is null when the struct
is optional; `ValueProjectionNode` is one `_apply_per_row` call; filter, group,
flatten and aggregate each get one line (a null list gives null, where the type
says the list is optional). `AssertPresentNode`, `LiftNode` and
`FieldAccessNode` are unchanged.

## 3. Plans and node values

`people` = Ada (age 36, address London, scores `[3, 4]`), Bo (age, address and
scores null), Cy (age 20, address Paris, scores `[]`). `P` is a `people` row's
type.

```
people.(address.(has_value(age)))                       => [true, null, true]
%0 = scan 'people' : P @ (A,)
%1 = field_access %0 "address" : {city: text}? @ (A,)   [{city: London}, null, {city: Paris}]
%2 = field_access %0 "age" : int? @ (A,)                [36, null, 20]
%3 = has_value %2 : bool @ (A,)                         [true, false, true]
%4 = value_projection from %1 %3 : bool? @ (A,)         [true, null, true]
```

```
people.address.(1)                                      => [1, null, 1]
%0 = scan 'people' : P @ (A,)
%1 = field_access %0 "address" : {city: text}? @ (A,)
%2 = literal 1 : int
%3 = lift %2 to %1 zip_depth 0 : int @ (A,)             [1, 1, 1]
%4 = value_projection from %1 %3 : int? @ (A,)          [1, null, 1]
```

```
people.{name, home: address.{city, who: name}}
%0 = scan 'people' : P @ (A,)
%1 = field_access %0 "name" : text @ (A,)               [Ada, Bo, Cy]
%2 = field_access %0 "address" : {city: text}? @ (A,)
%3 = assert_present %2 depth 1 : {city: text} @ (A,)    [{city: London}, error, {city: Paris}]
%4 = field_access %3 "city" : text @ (A,)               [London, error, Paris]
%5 = projection from %2 {city: %4, who: %1} : {city: text, who: text}? @ (A,)
                                                        [{London, Ada}, null, {Paris, Cy}]
%6 = projection from %0 {name: %1, home: %5} : {name: text, home: {…}?} @ (A,)
```

```
s_null.(xs[it > count(marks)])                          => null   (s_null null, xs = [1, 2, 3])
%0 = scan 's_null' : {g: int?, marks: int @ (A,)}?      null
%1 = scan 'xs' : int @ (B,)                             [1, 2, 3]
%2 = assert_present %0 depth 0                          error
%3 = field_access %2 "marks" : int @ (A,)               error
%4 = lift %3 to %1 zip_depth 0 : int @ (B, A)           [error, error, error]
%5 = aggregate count %4 : int @ (B,)                    [error, error, error]
%6 = function > %1 %5 : bool @ (B,)                     [error, error, error]
%7 = filter %1 by %6 : int @ (C,)                       error
%8 = value_projection from %0 %7 : int @ (C?,)          null
```

```
people.(scores.(name))                                  => [[Ada, Ada], null, []]
%0 = scan 'people' : P @ (A,)
%1 = field_access %0 "name" : text @ (A,)
%2 = field_access %0 "scores" : int @ (A, B?)           [[3, 4], null, []]
%3 = lift %1 to %2 zip_depth 1 : text @ (A, B?)         [[Ada, Ada], null, []]
```

Plan sizes in nodes, identical results:

| Query | #135 | Prototype |
| --- | --- | --- |
| `people.(address.(has_value(age)))` | 5 | 5 |
| `people.(address.(name))` | 4 | 4 |
| `people.address.(1)` | 6 | 5 |
| `people.address.city` | 5 | 3 |
| `people.{name, home: address.{city, who: name}}` | 8 | 7 |
| `people.(address.(age ?? 0))` | 8 | 7 |
| `people.(address.(age) ?? 0)` | 7 | 7 |
| `people.(address.(count(people)))` | 7 | 6 |
| `s_null.(xs[it > count(marks)])` | 9 | 9 |
| `customer.address.city` | 7 | 3 |
| `people.(scores.(name))` | 6 | 4 |
| `zs[it > 1]` | 7 | 5 |
| `ys.(count(xs))` | 6 | 4 |
| `count(ys)` | 4 | 2 |

## 4. Against #135 and #136

Disappears: `AssumePresentNode`, `RestoreNullNode`, `planner/lqp/optional.py`,
#136's `_skipping_null` wrapper; the executor cases for a null predicate in
`_filter`, a null row in `_group_by` and a null element in `_aggregate` (with
`optional_elements`); the "pending skips" analysis in the tests' executor; the
assertion in `scope.py` that a context has no optional axis; all nodes for
steps on optional lists and field access on an optional struct. The null-list
cases in filter, group, flatten and aggregate stay as one line each, now where
the type says the list is optional.

New: `ValueProjectionNode`; `ProjectionNode` may have an optional struct and
then an input edge at `()`; `AggregateNode`, `GroupByNode` and `FlattenNode`
accept an optional list and type their output optional; a context may have an
optional axis. 187 lines added, 42 removed, eight files.

## 5. Alternatives considered

1. A donor on every node of the body: not needed; with `x!` a body node in a
   null row computes an error value, which every node passes along and the
   step's node drops. It would also split shared nodes.
2. Only the step's own node carries it: adopted.
3. A lift gives null where the donor is null: for a null list main already
   does this; for one optional value it cannot replace the step's node
   (`name` in `people.(address.(name))` is not lifted; `has_value(age)` and
   `age ?? 0` turn null into a value), and it would put null into values
   typed present.
4. Compute and discard: adopted; clean only if what is discarded conforms to
   its type, which `x!` ensures and `assume_present` did not.
5. A physical plan: the logical plan needs only "null where `x` is null, body
   over `x!`"; whether body nodes run in null rows is a physical choice, read
   from the step node's `input` edge.
6. Zero-or-one-element list: rejected by the owner.
7. Honest optional types inside the body: rejected; the language types the
   value as present in the body.
8. Smallest change to #135 (make `assume_present` give error values): removes
   the executor cases, not the plan growth.
9. One value projection for a dot's whole body: identical results; one more
   node on every `x.{…}`, one or two fewer per later step in a chain on one
   optional value.

## 6. Risks and docs

- Contexts with an optional axis are new on main.
- Body work in null rows is still computed and discarded, as in #135.
- `r.f` (2 nodes) and `r.(f)` (4 nodes) give different plans for the same
  result.
- Not yet done: a `querydiff` run against `origin/main`, reviewer rounds,
  display and tooling for the new node, docs, snapshots (41 tests fail, all
  snapshots or node checks of cases main rejected).
- Docs made false: `lqp.md` and `invariants.md` (a projection's input edge
  only at non-empty cardinality; invariant 3), `operator-cardinality.md`
  (projection rows), `scope.md` (frames of `x.{…}` and `x.(e)` over `x!`),
  docstrings of the changed nodes, and the "not implemented yet" lists of
  `optional-values.md`, `error-propagation.md`, `field-access.md`,
  `aggregates.md`, `group.md`, `flatten.md`.
