# Steps on an optional value: decisions so far

1. No new axis. The optional value is not turned into a list of zero or one
   element for the step: plans would grow too much. (Owner, 2026-12-16.)
2. The projection node becomes a value projection: one value per row of its
   input, and no value where the input row is missing. A struct projection
   `x.{…}` is a value projection whose value is a struct literal. This node
   takes over what restore_null did. (Owner, 2026-12-16.)

   This lands first as its own refactor PR, with some deduplication in the
   LQP builder, in a new session started by the orchestrator. (Owner,
   2026-12-16.)

3. `x.f` on an optional struct stays a field access: it already gives no
   value for a missing struct. Other steps on one optional value read it
   as `x!` and end in the step's node. (Owner, 2026-12-16.)

4. A step's `x!` shows with the same text as a written `!`
   (`assert_present`); only its source span tells them apart. The span
   is the step's own text, `.(…)` or `.{…}`, since the step is what reads
   `x` as present (owner, #135 review, 2026-12-18; it was `x`'s text
   before). (Owner, 2026-12-16.)

5. Inside the body, lifts use `x` itself as their donor, not `x!`; `x!` is
   built only when the body reads `it` or a field. (Owner, 2026-12-16.)

6. Everything (old #135 and #136) goes into PR #135, rebuilt on this design;
   #136 is closed. If #135 is too big to review, parts move back into a
   reopened #136. (Owner, 2026-12-16.)

7. Language change A (owner, 2026-12-17):
   - A1: a projection `.(e)` / `.{…}` skips a missing value whether it is
     one optional value or a list's element; inside, `it` is always
     present. Filters `[p]` still see every element. This removes the
     `skips_null` flag: a projection skips exactly when its input is
     optional at its depth. `x!` stays. Goes into #135.
   - A2: `??`, `has_value` and `!` resolve the outermost `?` from the
     outside in: on a list that is not optional, its elements'. Its own PR
     off main, in a child session (brief in `a2-brief.md`); lands before
     #135 adopts A1.
   - B (a step `.?` that binds each value as it is) stays possible later;
     it does not clash with A. C (swap `.` and `?.`) is dropped.
   - For semi-structured data: implicit conversions to `dynamic` will be
     added, so `events.amount ?? 0` works on `list(dynamic?)`.

8. A projection gives null wherever its input's row is null, and only a
   null: an error in the input's row matters only where the body reads it.
   No node records whether it skips. (Owner, 2026-12-18.)

## Open

- Confirm `x!` in place of assume_present (worked on that basis, not yet
  said explicitly).
- A step on an optional list adds no node: its context keeps the list's
  optional axis (new on main: a context never has an optional axis today).
- Aggregates, group and flatten of an optional list give no value in their
  own node (one line each for a missing list), replacing #136's wrappers.
- How the projection shows that it skips null: the prototype prints
  `skips_null` at the end of its line (provisional; display needs the
  owner's confirmation).
- Display: plan graph, playground and hovers for the value projection and
  the optional axis.
- Outside this design: the `??` alignment bug, its own PR off main or with
  this work.

## Found while rebuilding on main after #183

- The projection node needs an explicit `skips_null` flag: types cannot tell.
  `people.(address.(age))` has a value that is already optional, and
  `rows.{…}` over a list of optional structs has the same input shape as a
  step on one optional value but binds each element as it is.
- `projected_value` (group's check that a key field is a plain element field)
  must not look through a projection that skips null: it no longer equals
  its value.

## References

- Prototype: branch `steps-on-optional-prototype` (this branch), rebuilt on
  main 255c60e (after the projection refactor #183).
- `fable-report.md` beside this file: the Fable subagent's report on the
  design, with plans, node values and the differential against #136.

## #135 review, 2026-12-18

1. `scope.md` says why a step on an optional list adds no `x!`: the `?` is
   on the list's axis, which the body keeps, and its elements are present.
2. `projected_value` looks through every projection again, as on main.
3. The dot's frame match does not need `bound_name=ast.IT`; the scope field
   is then removed altogether (item 5).
4. The step's `x!` and a written `!` keep separate constructions (owner: "Nah").
5. The step's `x!` is spanned at the step's own text (alternative E); the
   dot's frame carries no span. `_present` is inlined into `_projection`.
