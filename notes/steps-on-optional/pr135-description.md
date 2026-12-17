A step on an optional value skips null: where the value is null the step gives null, and where it is present the step applies to it as to a present value. Projections skip a list's missing elements the same way. Aggregates, `group` and `flatten` of an optional list give null where the list is null.

## What changes

- **Steps on one optional value.** For `x: T?`, `x.f`, `x.{…}` and `x.(e)` are typed as on a present `T`, and inside a body `it` (or the binder) is a `T`. A step that gives `U` gives `U?`, null where `x` is: `people.address.city` is `["London", null, "Paris"]` and `people.address.(1)` is `[1, null, 1]`.
- **Projections over a list's missing elements.** On a list that is not optional, `.{…}` and `.(e)` apply to each present element, with `it` present inside, and a missing element gives null: `marks.(it * 2)` is `[12, null, 16]` and `rows.(f * 2)` is `[10, null, -2]`. Resolve missing elements outside the projection, as `marks ?? 0` or `rows.f ?? 0` (#185). A filter still sees every element as it is: `marks[has_value(it)]` is `[6, 8]`.
- **Steps on an optional list.** `ys.(it + 1)`, `ys[it > 1]` and their chains give null for a null list, typed optional.
- **Aggregates, `group` and `flatten` of an optional list** give null for a null list, typed optional: `count(ys)` is `int?`. Their elements are checked as for a present list.
- Steps on a list of optional lists are accepted: a projection skips the missing inner lists.

## How

- A projection step whose input is optional at its depth reads it as `x!` (an `AssertPresentNode`, spanned at the step's source and shown as a written `!`), so in a null row its body holds error values, and its `ProjectionNode` gives null where the input is null, whatever its value holds there. Whether a projection skips null is read from its input's type; there is no flag.
- `x.f` stays a `FieldAccessNode`, which already gives null for a null struct. Lifts in a body use `x` as their donor.
- A step on an optional list adds no node: the optional axis stays in the context, and `_apply_per_row` already gives null in a null list's rows. Filter, `group`, `flatten` and the aggregates give null for a null list in their own node.
- The check that rejected these steps is gone. `group`'s test for a plain field read does not look through a projection that skips null.
- Executor: a skipping projection, and one line each in filter, `group`, `flatten` and the aggregates for a null list whose type says it may be null. No kernel accepts a null its type rules out: the tests' type-checking executor is unchanged.

## Queries whose result changes

`tools/querydiff.py compare origin/main --generated 8000 --numeric 2000 --seed 3`, 17,267 queries (corpus and generated, including the optional catalog, which the generator now covers):

- **error → ok, 1,544**: steps on optional values and optional lists, lists of optional lists, and aggregates, `group` and `flatten` of optional lists, all "not supported yet" on main.
- **error → error, 1,727**: a "not supported yet" message replaced by the real error it hid, such as a `bool?` filter predicate, `??` or `!` on a present value, or `group` over optional elements.
- **ok → error, 20**, all from projections now skipping a list's missing elements:
  - 18 resolve the element inside the projection, now present: `marks.(it ?? 0)`, `marks.(has_value(it))`, `marks.(it!)`, `rows.(f ?? 0)`, `rows.(it ?? r)`, `(people.age).(it ?? 0)` and similar, one a filter predicate that became `bool?`. Each has a form outside the projection: `marks ?? 0`, `has_value(marks)`, `marks!`, `rows.f ?? 0`.
  - 2 group a struct projection over optional values, `group(marks.{m: it}, …)`: the structs are now optional, and `group` over optional elements is not supported yet.
- **ok → ok with a different value, 5**: a projection over a list with missing elements whose body does not read the element, such as `marks.(r => zs)`, now gives null for the missing ones.
- **ok → ok, other differences**: plans, hovers and binder types inside projections over optional elements.

## Docs and site

The optional values, resolving, aggregates, group, flatten, field access and error propagation pages, and the implementation pages for the LQP, scope, execution and operator cardinality. The tour's optional values section gains `flatten(customers.orders.items).{name, off: discount.{amount: it, net: price - it}}`, a struct per discount that is null where an item has none, and the roadmap marks optional values as done.
