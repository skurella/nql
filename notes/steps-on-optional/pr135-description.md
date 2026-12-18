A step on an optional value skips null: where the value is null the step gives null, and where it is present the step applies to it as to a present value. Projections skip a list's missing elements the same way. Builds on #136 (aggregates, `group` and `flatten` of an optional list).

## What changes

- **Steps on one optional value.** For `x: T?`, `x.f`, `x.{…}` and `x.(e)` are typed as on a present `T`, and inside a body `it` (or the binder) is a `T`. A step that gives `U` gives `U?`, null where `x` is: `people.address.city` is `["London", null, "Paris"]` and `people.address.(1)` is `[1, null, 1]`.
- **Projections over a list's missing elements.** On a list that is not optional, `.{…}` and `.(e)` apply to each present element, with `it` present inside, and a missing element gives null: `marks.(it * 2)` is `[12, null, 16]` and `rows.(f * 2)` is `[10, null, -2]`. Resolve missing elements outside the projection, as `marks ?? 0` or `rows.f ?? 0` (#185). A filter still sees every element as it is: `marks[has_value(it)]` is `[6, 8]`.
- **Steps on an optional list.** `ys.(it + 1)`, `ys[it > 1]` and their chains give null for a null list, typed optional.
- Steps on a list of optional lists are accepted: a projection skips the missing inner lists.
- Steps inside `group`'s `by:` and `into:` on an optional list now work: `group(opt_rows, by: {k2: it.k})`.

## How

- A projection step whose input is optional at its depth reads it as `x!` (an `AssertPresentNode`, spanned at the step's own text, `.(…)` or `.{…}`, and shown as a written `!`), so in a null row what its body reads of the input are error values. A `ProjectionNode` gives null wherever its input's row is null, whatever its value holds there; on an input that cannot be null that changes nothing, so no node records whether it skips. An error value in the input's row matters only where the body reads it, as on main: `[mark, 1 // 0].(5)` is `[null, 5]`, like `[1 // 0, 2].(5)`, which is `[5, 5]`.
- `x.f` stays a `FieldAccessNode`, which already gives null for a null struct. Lifts in a body use `x` as their donor.
- A step on an optional list adds no node: the optional axis stays in the context, and `_apply_per_row` already gives null in a null list's rows; a filter gives null for a null list through its `skip_nulls_and_errors` (#136).
- The check that rejected these steps is gone. `group`'s test for a plain field read does not look through a projection that skips null.
- No executor code accepts a null its type rules out: the tests' type-checking executor is unchanged.

## Queries whose result changes

`tools/querydiff.py compare origin/main --generated 8000 --numeric 2000 --seed 3`, 17,365 queries (corpus and generated, including the optional catalog, which the generator now covers):

- **error → ok, 1,467**: steps on optional values and optional lists, on lists of optional lists, and inside `group`'s arguments on an optional list, all "not supported yet" on main.
- **error → error, 1,597**: a "not supported yet" message replaced by the real error it hid, such as a `bool?` filter predicate or `??` or `!` on a present value.
- **ok → error, 8**, all from projections now skipping a list's missing elements:
  - 6 resolve the element inside the projection, where it is now present: `marks.(it ?? 0)`, `marks.(has_value(it))`, `marks.(it!)`, `rows.(f ?? 0)`, `rows.(it!).f`, `people.(marks.(it ?? age))`. Each has a form outside the projection: `marks ?? 0`, `has_value(marks)`, `marks!`, `rows.f ?? 0`, `rows!.f`, `people.(marks ?? age)`.
  - 1 filters by a predicate that is now `bool?`, because the projection before it gives optional elements.
  - 1 is lost for now: `group(marks.{m: it}, by: {m})`. Structs built over a list's optional values are now optional, and `group` over optional elements is not supported yet, so grouping by a bare optional value cannot be written. Grouping by an optional field of present structs still works: `group(people.{a: age}, by: {a})`.
- **ok → ok with a different value or type, 66**: a projection over a list with missing elements now gives null for them, and its result type is optional there. `rows.(1)` was `[1, 1, 1]` and is `[1, null, 1]`; `marks.{m: it}` was a list of `{m: int?}` and is a list of `{m: int}?`.
- **ok → ok, plans and hovers only, 24**: `it` and binders inside such projections are typed present.

Corpus queries that resolved a list's missing element inside a projection are rewritten in the form that resolves it on the list, and the projection forms are kept as annotation errors.

## Docs and site

The optional values, resolving, projection, field access and error propagation pages, and the implementation pages for the LQP, scope, execution and operator cardinality. The tour's optional values prose covers steps, and it gains `flatten(customers.orders.items).{name, off: discount.{amount: it, net: price - it}}`, a struct per discount that is null where an item has none. With #136, optional values are done: the landing roadmap marks them Done and the Language page no longer lists them as planned; `??` on lists and `group` over optional elements remain in the language pages' not-implemented lists.
