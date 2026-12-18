# Brief: explicit casts (child session)

## Owner decisions so far (settled; quote them, don't reinterpret)

- 2026-12-05, a cast of a list names the type of the whole value: "applying a cast to a list should require the type of the whole value. Casts are not just to make operations work - they're also a way for a user to assert the actual shape of data they're working with." (direction doc decision 7; `docs/language/casts.md` still shows the old per-element rule and its Direction section says this decision reverses it.)
- 2026-12-12, Q1 (a value inside a list fails to convert): "the list - more predictable and consistent" — the whole list fails.
- 2026-12-12, Q3 (may a target add `?` the value lacks): "I think all supported conversions should be possible with a single cast, including casting multiple fields of structs into different types, adding and dropping optionals, etc. Agree? But let's be sure to discuss the corner cases of `::?` - here it's more complicated."
- 2026-12-12, a cast's target: "A cast's target should be an ordinary expression. We might want to put some limitations on it, e.g. that it needs to evaluate to a constant. But it shouldn't have special resolution rules." Types could later live in a namespace `type` (`type.timestamp` when a field shadows `timestamp`; namespaces importable; reaching the top-level scope punted) — "This particular thing can likely be punted, but let's be sure to record it somewhere."
- 2026-12-12, types are values first: "type should be a value, so a query `int` should yield that type"; `struct` a scalar function with named arguments, `list` one with one positional argument. Also floated: executing a sub-LQP while the main LQP is built (constant type expressions, a path to dependent types) — "feel free to push back".
- Earlier: a cast from an optional value needs `!` (`maybe_created!::date`), and `::` binds like `!`, applying to the expression immediately on its left (`rows.bonus::float` is `rows.(bonus::float)`) — see `answer-cast-bang.md` here for the exact wording put to the owner.

## Open

- Q2: `::?` — the owner asked "tell me more - what are the options?"; not answered yet.
- Q4 text forms of conversions (default type catalog), Q5 plan text of a cast, Q6 error wordings: never put to the owner.
- Which cast is "explicit" vs implicit is settled in code: `CastNode` has no implicit flag; implicit casts go through `Builder._cast`, `cast_if` is reserved for `::?`.

## State of main (check yourself)

- Types are values: `int`, `int?`, `list(int)` (#182); `struct(…)` waits on variadic parameters, which wait on the generic-signatures PRs — so cast targets that are structs come later.
- Implicit casts, `Conversion`, `CastNode`, the type catalog: merged long ago.
- `explicit-casts-old-prototype` holds only the old implicit-casts stack (no explicit-cast code); the plan here (`plan-explicit-casts.md`) predates #157-#191 and is a source of examples and questions, not a plan to follow.
