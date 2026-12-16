# Projection split: plan

Goal (owner's words): "The projection node becomes a value projection: one value per row of its
input, and no value where the input row is missing. A struct projection x.{…} puts a struct literal
node inside it as its value." It "should also deduplicate some code in the LQP builder".
This PR is a pure refactor: no query's result, error or hover type changes. The "no value where the
input row is missing" rule is NOT in this PR (it belongs to the later optional-steps change; today
`rows.{a: f}` over a list of optional structs gives a struct for a null element, and must keep doing so).

## Settled by the owner

1. Every projection step gets a ProjectionNode: `x.(e)` -> Projection(input, value: e) (main builds no
   node for `x.(e)` today); `x.{f}` is built exactly as `x.({f})` (they already give identical plans
   on main) -> Projection(input, value: Struct(f)).
2. The fieldless donor of a step whose elements are lists (`_step_context`) becomes a projection whose
   value is the singleton `{}`: Projection(input: t at (A, B), value: Struct{} at ()) : {} @ (A,).
3. Display: node class `StructNode`, text `struct {b: %2, c: %4}`; projection text
   `projection %5 over %1` (value, then input); plan graph kind `struct` (field-name roles on its
   edges), projection keeps a dashed shape ("donor") input edge and a `value` edge; landing page plan
   sample (web/components/LandingPage.tsx) updated.

## Nodes (python/nql/planner/lqp/__init__.py)

- `StructNode(fields)`: one struct per row of its cardinality K; every field starts with K; element not
  optional; no input. A StructNode with no fields has K == () (it has nothing to give its rows).
- `ProjectionNode(input, value)`: one value per row of `input`; output type is `value`'s type.
  General case: input's cardinality is a prefix of value's (the context K), output == value's type.
  Donor case (only): value is a StructNode with no fields at (), output is `{}` at a cardinality that is
  a proper prefix of input's.

## Builder (python/nql/planner/lqp/builder.py) — what is deduplicated

- `_struct_projection` removed: `.{b => fields}` is built through the value projection path as
  `.(b => {fields})` (binder recorded once, element scope from `_element_scope`). Today the two methods
  set up the same frames in two ways (`push` vs `_element_scope`).
- `_visit_struct` drops `projection_input = scope.context.input if input_cardinality else None`: a struct
  is the same node bare, inside a projection, or as a function argument. With no fields in a non-empty
  context, it is the singleton `{}` lifted to the context (`_lift_to_context`), as a literal is.
- The projection node's input is the body context's input (`scope.context.input`): the dot source, or
  the donor when the source's elements are lists.
- `apply_argument` (function arguments `by:`, `into:`) returns Projection(to, struct).
- `_step_context` donor built as decision 2.
- `group`'s output rows (declarations.py): a struct of key + into fields (no projection: no step is
  written), lifted onto the group node when it has no fields. `group`'s check of key fields reads the
  fields from the key projection's value (a StructNode, or the lifted empty struct).

## Executor

- StructNode: `_apply_per_row(depth, assemble, *columns)` (depth 0: a dict).
- ProjectionNode general: `_apply_per_row(len(input axes), lambda _row, v: v, input, value)`, so the
  input's null lists / error values at its axes propagate as today's `_project` does (input walked with
  the columns). Donor: `_apply_per_row(len(output axes), lambda _row: {}, input)`.
- `_project` removed.

## Display / tooling

format.py, visitor.py (slots: projection `input`, `value`; struct `fields`), plan_graph.py
(`_is_shape_slot`: projection input), web PlanGraph ROLE_KINDS add `struct`; web snapshot regenerated;
landing page sample; screenshots before/after.

## Docs

Update statements made false: docs/implementation/lqp.md (ProjectionNode sections, example diagram),
name-lowering.md, invariants.md (#15), operator-cardinality.md; check lifts.md, cardinality.md,
scope.md. No direction pages.

## Verification

- Full suite; snapshots updated (plan text only — results/errors must not change: check the snapshot
  diff touches only plan lines).
- `tools/querydiff.py compare origin/main` on corpus + generated: only `plan` differences, no
  value/error/kind differences.
- Playground outputs on origin/main vs branch for every query in python/tests and web examples: results,
  errors, hover types equal; plan text/graph differ as designed.

## Settled after review
4. Function arguments (`by:`, `into:`) give the struct alone (StructNode, or `{}` lifted when empty); no projection node.
Review fixes: group's is_element_field looks through ProjectionNode (add `group(courses, by: {title: it.(title)})`,
`by: {title: title.(it)}`, `by: {title: it.(c => c.title)}` to corpus); spans: projection of `.{}` gets suffix_span,
StructNode gets the ast.Struct span (not recorded in _built), empty-struct lift gets the struct span;
differential executor test old _project vs Struct+Projection on nulls/errors/empty lists at every depth; test `(error).(5)`-like depth-0.

## Status
- Implementation committed on branch `projection-holds-one-value` (WIP: docs, web, executor differential test, comparisons pending).
5. Keep `field_access` (owner).
6. Accept alignment-letter shifts (owner: "I absolutely do NOT care about letters changing, code conciseness and consistency are what matters most").

## Verification so far
- Executor differential (old `_project` vs StructNode + ProjectionNode, generated values with null lists, error values, empty lists, depths 0-3): 350,324 cases, 0 differ. Script: kept in session scratchpad (diffcheck/executor_diff.py).
- Playground snapshot, origin/main vs branch: 1520 shared queries; results, errors, hover types identical; result-type letters differ in 5 (accepted, decision 6); plan/graph differ in 706; 4 new corpus queries.
- querydiff compare origin/main (default sizes): 9882 queries, only `ok -> ok [plan, graph]` (5123); no value, error or outcome change.
- Pending: larger querydiff run, implementation review, landing page + graph screenshots.

## Later decisions
7. A projection step's node spans its own `.(…)` suffix (owner).
8. Plan graph labels each edge with its slot's name: a projection's input edge reads `input`, a lift's `donor` (owner: A).
Review round 1 fixes applied: group keys through `it.(it).f`; docs (operator-cardinality table, lifts, worked-examples, rewrites-compared, name-lowering), `StructNode.empty()`, `ProjectionNode.is_donor`.

Review round 2: no substantive findings; name-lowering sentence fixed. Plan graph edge-fit fix added. Leftovers for handover: projected_value assumes a projection equals its value (optional-steps change must revisit); group matches the lifted-{} shape and builds its own lift.

PR #183 opened. Tooling re-adds the Claude Code footer to the description on every edit: on merge, pass the description without it as the squash body.

Depth commit (owner asked, to compare): ProjectionNode and LiftNode take `depth`; Context records depth; donor removed. querydiff 40,871 queries: only ok -> ok [plan, graph] (33,120). Lift-depth executor differential 100,000 cases, 0 differ. Pending: owner confirms depth shown on every projection/lift line; owner comment on GroupFunction.build length.

## Decision: `group` keeps its `{}` special cases

The owner asked whether `group` could rely on `apply_argument` lifting the
struct rather than special-casing `{}` (the lifted-`{}` arm of the key match
and the `if not output_fields` branch). After the alternatives were laid out
(read the key's fields only when checking one; a `Call.struct(fields, to)`
sharing the builder's struct construction), the owner decided: the special
case may remain in `group`.

## Decision: keep `projected_value`

`group`'s key check looks through projection nodes with `projected_value`, on
the key field and on what it reads from; without it `group(courses, by:
{title: it.(title)})` and `group(students, by: {cohort: it.(it).cohort})`,
accepted on main, are rejected. The owner: keep it. Handover: the
optional-steps change must revisit it, since a projection that skips missing
rows is no longer equal to its value.

## Merged and handed over

#183 merged as 255c60e (squash). Handover sent to the orchestrator:

- `projected_value` (declarations.py) assumes a projection equals its value;
  the optional-steps change must revisit it.
- Undecided: splitting `GroupFunction.build` (~198 lines) into
  `_group_input`, `_check_key_names` and `_into_fields`.
- The owner's pending draft review 6372443006 on #183 is still pending.
- Branches `projection-holds-one-value` and `projection-holds-one-value-notes`
  can be deleted by the owner.
