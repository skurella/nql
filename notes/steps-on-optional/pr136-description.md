Aggregates, `group` and `flatten` of an optional list give null where the list is null, and their result is typed optional. On main they are "not supported yet". Independent of #135 (steps on an optional value); either can land first.

## What changes

- **Aggregates.** For `ys: list(int)?`, `count(ys)`, `sum(ys)`, `min(ys)`, `avg(ys)` and `single(ys)` give null where `ys` is null, typed `int?` (`float?` for `avg`). Inside a list, `people.(count(scores))` is `[2, null, 0]`. The elements are checked as for a present list: `any(zs)` and `sum(grid)` stay annotation errors.
- **`group`** of an optional list gives null where it is null, and its groups list is typed optional. `group` over a list with optional elements stays unsupported.
- **`flatten`** of an optional list gives null where it is null, typed optional; a null inner list still adds no elements.

## How

- `AggregateFunction`, `GroupFunction` and `FlattenFunction` accept an optional list and type their output optional there. `AggregateNode`, `GroupByNode` and `FlattenNode` check that their output is optional exactly where the list is.
- The executor's `_apply_per_row` gains `skip_nulls_and_errors`: a row that holds an error value gives that error, and otherwise a row that holds null gives null, without calling the row's function. Operators, casts, field access, filter, `group`, `flatten` and the aggregates use it in place of their own checks, which also replaces `_pointwise`; `has_value`, `??` and `!` leave it off. That is how `group`, `flatten` and the aggregates give null for a null list. Compared old against new on 355,642 generated values (nested lists at depths 0 to 3, with empty lists, nulls and error values in every position): no difference.
- `is_optional_from`, no longer used, is removed.

## Queries whose result changes

`tools/querydiff.py compare origin/main --generated 8000 --numeric 2000 --seed 3`, 13,172 queries. The generator on main does not reach optional lists, so it was also run with #135's generator, which covers the optional catalog: 17,129 queries.

- **error → ok**: 22 on the corpus and 81 with #135's generator, all aggregates, `group` and `flatten` of an optional list that were "not supported yet".
- **error → error**: 6 on the corpus and 176 with #135's generator, a "not supported yet" message replaced by the error it hid, such as an aggregate's element type (`any(zs)`) or `group` over optional elements.
- No query that worked changes.

## Not in this PR

A step inside `by:` or `into:` of a `group` of an optional list, such as `group(opt_rows, by: {k2: it.k})`, still gives "steps on an optional value are not supported yet": the context there has an optional axis, which steps support only with #135. `group.md` lists it as not implemented.

## Docs and site

The aggregates, group and flatten pages, `flatten`'s status (implemented), and the operator cardinality table. The tour's optional values prose says that an aggregate, `group` or `flatten` of a list that has no value gives none. The roadmap and the Language page's planned features change with whichever of #135 and #136 lands second.
