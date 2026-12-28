# Implementation plan: rebuild #155 on main

The brief is `plans/sort-rebuild.md`. This file is the implementation session's
concrete plan, per commit, and its log of decisions and findings. Items marked
**(choice)** are this session's implementation choices, open to review; owner
decisions are only those in the brief.

Branch: local `sort-rebuild`, pushed to `sort-prefix-spike` (#155), based on
`origin/main` 8b8e68e.

## Commit 1: A scalar function gives its signature for its arguments' types

Refactor, no output change. Mirrors main's aggregate precedent
(`Aggregate.signature_for` → `AggregateSignature` with whole types).

- `nql/functions/kernels.py`
  - `ScalarOp` becomes abstract, like `Aggregate`: `name`,
    `takes_null_and_error_elements`, abstract `arities: frozenset[int]` (how many
    arguments a call may give; the builder's `_operator` and
    `bind_scalar_arguments` read it instead of `signatures`), and abstract
    `signature_for(arguments: tuple[NqlType, ...], type_catalog) -> ScalarSignature | str`.
    `arguments` are the arguments' element types (`element_of`: one element per
    row, not lists, `?` kept); the `str` is the annotation error message, as for
    aggregates.
  - New `ScalarSignature(declared_by: ScalarOp, parameters: tuple[NqlType, ...],
    result: NqlType, apply: ScalarApply)`: the element type each parameter takes
    (after an implicit cast), and the result's element type, optional as the
    signature decides.
- `nql/functions/signatures.py`: `Signature` stays the declared form for
  primitives (`choose_signature`, implicit casts unchanged). Its `declared_by`
  and `bind_signatures` are no longer read by anything (an LQP node holds a
  `ScalarSignature` or an `AggregateSignature`, each with its own
  `declared_by`), so they go, and `Signature[Declarer, Apply]` becomes
  `Signature[Apply]` **(choice)**.
- `nql/functions/declarations.py`
  - `ScalarFunction(Function, ScalarOp)` keeps `build`: it asks
    `signature_for` with the arguments' element types, raises the message as an
    `AnnotationError`, casts each argument whose element kind differs from its
    parameter's (as `AggregateFunction.build` does), lifts as today and builds
    `FunctionNode(output_type=wrap(signature.result, cardinality), …)`.
  - New `DeclaredScalarFunction(ScalarFunction)` **(name: choice; precedent
    `ScalarAggregateFunction`)** holds `signatures`; `arities` from them;
    `signature_for` runs `choose_signature` on the element kinds and gives
    parameters `NqlType(declared parameter, optional=argument.optional)` and
    result `NqlType(declared.result, optional=any argument optional)`. The
    unary/binary error texts move here unchanged.
- `nql/planner/lqp/__init__.py` `FunctionNode`: holds a `ScalarSignature`. Its
  invariants: as many arguments as parameters; each argument's element is its
  parameter (`same_type`); the output's element is the signature's result; shared
  axes; output optional exactly where an argument is (kept in this commit).
  It no longer checks the signature is one of a declared list (as
  `AggregateNode` does not).
- `nql/functions/default_catalog.py`: `ScalarFunction(...)` → `DeclaredScalarFunction(...)`.
- Executor, format, plan graph: read `signature.declared_by` as today.
- Tests: `tests/exec/test_executor/test_error_values.py`, `test_operators.py`,
  `tests/planner/lqp/test_annotator.py`, `tests/functions/*` adapt; unit tests of
  `DeclaredScalarFunction.signature_for` in `tests/functions/test_declarations.py`.
- Check: playground snapshot (`npm run test:update-snapshots` in `web/` shows no
  diff: it covers every corpus and site query: plan text, graph, hover types,
  results, errors) and `tools/querydiff.py compare origin/main` with generated
  queries reports no difference.

## Commit 2: Comparisons on every ordered primitive

- `nql/types/catalog.py` **(names: choice)**
  - `Order(primitive, position: Callable[[Value], Any])`: a primitive's order.
    `position` maps a present value to a Python value; two values compare as
    their positions do, `=` included. One name for the fact: *order*.
  - `TypeCatalog.orders: tuple[Order, ...]` (no default): each for a declared
    primitive, at most once; a primitive without one is unordered.
  - `TypeCatalog.order(primitive) -> Order | None`: `bool`'s is the language's
    (`false` before `true`), `type` has none, others as declared.
  - `orderability_problem(element, type_catalog) -> str | None`: why values of
    an element type have no order (commit 2: a primitive without an order;
    commit 3 adds structs and list fields).
- `nql/types/default_catalog.py`: orders for `int` (value), `float` (value, NaN
  after every float: position `(1, x)` or `(2,)`), `text` (code point: the str),
  `timestamp` (its ISO text, as stored).
- `nql/functions/declarations.py`: two `ScalarFunction` subclasses
  **(choice)**, each with `arities = {2}`:
  - `OrderComparisonFunction(name, holds: Callable[[int], bool])` for `<`, `<=`,
    `>`, `>=`: `signature_for` builds, for each ordered primitive of the catalog
    and `bool`, a `Signature((p, p), BOOL, apply)` and runs `choose_signature`
    over them, so `1 < 1.5` keeps its implicit cast and the error texts stay;
    `apply` is `holds(sign of position(a) vs position(b))`.
  - `EqualityFunction(name, equal: bool)` for `=`, `!=`: same, `apply` is
    `(position(a) == position(b)) == equal`.
  The Python value classes stop being asserted per signature for these (the
  float position asserts its class).
- Changes to existing results: `"a" < "b"`, `true < false` (errors family) move
  to results; `=` on timestamps is new (`test_scalar_ops.py` asserts none); NaN:
  `NaN = NaN` is `true`, `NaN > x` for every other float. `1 = 1.0` unchanged.
- `tools/querydiff.py`: the generator learns text, bool and NaN comparisons
  (NaN from `1e400 - 1e400`).
- Tests: `scalar_expressions` gains `"Z" < "a"`, `false < true`, `"a" <= "a"`,
  `"b" >= "a"`, NaN cases; `tests/types/test_type_catalog.py` for `order`;
  `tests/functions/test_default_catalog/test_scalar_ops.py` for timestamps.
- Docs: `operators.md` (table, intro), `primitives.md` (each primitive's order).
  Site: tour, Language page, landing roadmap (per `web/AGENTS.md`).
- PR text: before/after of every corpus query and generated queries.

## Commit 3: Comparisons on structs

- `orderability_problem` takes structs: every field orderable, no list field
  (`field 'x' is a list`), recursively.
- Both comparison functions accept two structs that are the same type with `?`
  removed at every level and alignments ignored (`same_type(a, b,
  alignments=False, optional=False)`); no implicit cast inside a struct, so
  `{a: 1} = {a: 1.0}` stays an error. Result `bool`, optional when either
  argument is optional at any level (a new helper walking struct fields).
- `FunctionNode`: an optional argument gives an optional output (implication,
  no longer equivalence).
- Kernel (`nql/functions/kernels.py`), built once per signature from the struct
  type and the catalog's orders:
  - order (`<` …): fields in order; a field whose sides are equal moves on; the
    first field that is not: an error value on either side gives that error, a
    null on either side gives null, otherwise decides. All equal: equal.
  - equality (`=`, `!=`): per field equal/differs/null/error, combined as `and`:
    a differing field gives `false` wherever it is; else an error gives the
    error; else a null gives null; else `true`. Nested structs recurse.
  `_pointwise` keeps screening only top-level null and error elements.
- querydiff learns struct comparisons (optional fields, nested structs, list
  fields as errors).
- Tests: a `comparisons` family (or `scalar_expressions` entries) on UNIVERSITY
  and OPTIONAL: `people.{age} = {age: 36}`, `{a: null…}` via optional catalog,
  nested structs, list field errors, `{a: 1} = {a: 1.0}` (casts corpus already).
- Docs: `operators.md`.

## Commit 4: sort (ascending)

Ported from the archive branch, adapted to `ListType` and `ScalarFunction`.

- `nql/functions/kernels.py`: `sort_key(element NqlType, type_catalog)`: the
  same order as commits 2-3 (shares the per-primitive `Order.position` and the
  struct field walk), plus null after every present value. Errors in a key:
  the executor fails that row's list.
- `SortNode(input, key)` in `nql/planner/lqp/__init__.py`, holding the key's
  Python sort key; output: input's type at `(K…, A', R…)`, `A'` fresh
  (`Minted.ROWS`).
- `SortFunction` in `declarations.py`: `by:` is a `FUNCTION` parameter through
  `apply_argument`; its context becomes the step context one axis past `K`
  (`builder._step_context(to, len(K) + 1, …)`), a no-op for `group`, whose
  input has exactly one axis past `K`. A new `Default.ELEMENT` that `sort`
  lowers itself (the key is the element, which must be orderable and not a
  list).
- Executor `_sort`: stable, per row of `K`; a key that is an error value makes
  that row's list the error.
- Display: LQP text `sort %a by %b`, plan graph kind `sort` (owner confirms).
- Docs and site as the brief lists; querydiff learns `sort`.
- Tests: a `sort` family on a catalog with `transactions` (added to
  `tests/catalogs.py`: varying sizes, ties, null keys on OPTIONAL), executor
  unit tests in `tests/exec/test_executor/test_sort.py`.

## Commit 5: desc and asc

Ported from the spike; direction on `ListType` (and so on `Axis`), no
default. Details planned when commit 4 is in; the open question on a `desc`
field inside a struct is asked then.

## Commit 6: direction page trimmed

## Log

- 2026-12-16: plan written; Fable plan review round 1: no blocking finding.
  Folded in:
  - `ScalarSignature` carries `parameter_names` (the visitor names a
    `FunctionNode`'s slots from it). Done in commit 1.
  - `FunctionNode` compares argument and parameter types with
    `alignments=False`. Done in commit 1.
  - Commit 1 is committed (f6f63d6); the playground snapshot
    (`npm run test:update-snapshots`) shows no change.
  - Commit 2: `Order.position` renamed `Order.compare_as` (`position` is a
    repo term for an axis). Value-class asserts kept for every primitive
    order. One helper turns a `choose_signature` result into a
    `ScalarSignature | str` for declared and comparison functions alike.
    Every `TypeCatalog(...)` in tests states `orders=`.
    `orderability_problem` moves to commit 3, its first caller.
  - Commit 3: each parameter is that argument's own element type; the
    cast is decided from the chosen conversions, never for structs. One
    compare per type gives before / equal / after / null / error; `<`
    and friends map it; equality combines per field as `and`. A field
    null on either or both sides is null, never equal. Tests:
    `{a: null, b: 1} < {a: null, b: 2}` null; `{a: null} = {a: null}`
    null; `{a: null, b: 1} = {a: null, b: 2}` false; `{} = {}`, `{} < {}`;
    a different field order is an error; a struct with a `type` field;
    error against null field; a top-level optional struct; NaN in a field;
    `0.0 = -0.0`. Docs: `operators.md` "Optional operands" (an optional
    field makes the result optional); site; web snapshot; querydiff
    before/after (`rows = rows` changes its error text).
  - Commit 4: a key with an error value at any depth fails that row's
    list; `sort_key` shares only the per-primitive order with commit 3
    (null last at every level, where `<` gives null).
  - Commit 5: whether `same_type` sees the direction also decides commit
    3's struct check and `common_type`.
  - Timestamps as ISO text: recorded in `primitives.md` as the default
    catalog's order; no test catalog has a timestamp field.
  Asked the owner (language semantics): does `=` exist only on ordered
  types?
- 2026-12-16, **owner decision**: equality and ordering are separate
  traits ("Imagine we want to have a type for coordinates - equality
  should work without ordering"). Consequences this session draws (state
  them in the PR): an ordered type also has equality, and its `=` agrees
  with its order; a struct has equality when every field has, and an
  order when every field has. Implementation **(choice)**: the type
  catalog declares, per primitive, `Comparison(primitive, compare_as,
  ordered)`: values are equal when their `compare_as` are, and, when
  `ordered`, compare as their `compare_as` do. One record, so equality and
  order cannot disagree. `bool` is the language's (equality and order);
  `type` has neither, as today. `orderability_problem` becomes two checks
  (equality, order) in commit 3.
- 2026-12-16: commit 2 committed (3a733b7, local branch `sort-rebuild`
  in worktree; not pushed yet). querydiff compare origin/main, 10,000
  generated + 10,000 numeric, seed 1 (22,890 queries): 931 error -> ok
  (all text or bool comparisons), 78 value changes (all NaN), 8 error-text
  changes (a comparison of `bool?` comparisons in a filter now fails as a
  `bool?` predicate). Tour gets `customers[name < "C"].name`. Fable review
  of commits 1-2 running. `plans/direction-page-at-cd6b7d5.md` keeps the
  direction page as #155 had it, since the force-push replaces that branch.
- 2026-12-16: Fable review of commits 1-2: nothing blocking. Applied:
  timestamps compare as the instant (time order, the owner's default; no
  offset = UTC); `holds` is `operator.lt` etc.; docs keep the rule in
  `operators.md` only, drop the forward `sort` claim; builder tests for an
  equality-only primitive and one with no comparison; `ScalarSignature`
  name checks tested. Not done, reported: `min`/`max` still numeric-only
  (open question for the owner); an implicit cast can give `<` to an
  unordered primitive (stated in the commit message); comparison
  signatures are rebuilt per call (no CSE yet).
- Commit 3 committed; querydiff vs commit 2: 300 error -> ok (struct
  comparisons), 127 error texts extended with the field. Branch pushed to
  `sort-prefix-spike` (714ba1b); #155 title and body updated. The PR tool
  re-adds the Claude footer on every edit: tell the owner.
- Commit 3 review (Fable): no bug; applied: equality-only struct field
  test, more corpus cases, field paths in errors (`field 'a.t'`), helpers
  split, `optional_anywhere` moved to `types/type.py`, shared kernel
  prelude, docs sentence moved, querydiff generator fixes numeric type per
  field. Web snapshot refreshed at commit 3.
- Commit 4 (`sort, ascending`, 18b828b) pushed. querydiff vs commit 3:
  334 error -> ok, 67 error -> error, all queries calling `sort`. Fable
  review running. Display choice to confirm with the owner: plan-graph
  edges of `sort` show roles (input, key), as `group`'s do.
- Next: ask the owner the open desc question (desc on a field inside a
  struct value), then commit 5.
- Sort review (Fable): no code bug. Applied: docs that still said `sort`
  is planned (functions, syntax-summary, operator-cardinality, alignments,
  lqp, name-lowering, invariants); sort.md on optional elements with `by:`;
  corpus cases (`*` in by:, outer names, binders on lists, sort of sort,
  sort in filters, optional structs); tour example that visibly reorders;
  querydiff sort in filters, pipes, group's into:; names (`context_depth`);
  three more SortNode violation tests. Kept: ordering.md's "no type records
  the order" follows owner decision 1 (lists carry no ordered flag).
  Skipped (nit): pointing the "field is a list" error at the field's span.
  Amended commit pushed (e162f5c); querydiff vs commit 3: 419 error -> ok,
  108 error -> error, all calling sort.
- Waiting on the owner: desc inside a struct value (asked, recommended
  option A: it does not count).
- Rule relayed by the orchestrator (rules PR #177): after a rebase, push
  only when the PR itself changed or the rebase changes it fundamentally;
  every push re-runs CI. For #155: push after a commit's content changes,
  not after a plain rebase onto main.
- #178 ("A parameter is one record", 3adc517) landed. The four commits are
  ported onto it locally (branch `sort-rebuild-178` in the work worktree:
  da6a6a1, 2cf1255, 955cc9b, 142766b; each passes ruff, pyright, pytest).
  `ScalarSignature.parameters` are `Parameter[NqlType]` records (no
  `parameter_names`); declared `Signature[Apply]` keeps #178's records
  and drops its declarer binding; `Default.ELEMENT` lives in
  `signatures.py`; `SortFunction` declares `parameters` with
  `positional_parameter`/`named_parameter`. Not pushed (new rule): the
  push goes with the next change to #155.
- Owner on desc inside a struct: prefers that it counts; asked whether it
  needs more code. Offered option 1 (sort reads directions from the key's
  plan, into structs written in `by:`) vs option 2 (direction in struct
  field types); recommended 1. Waiting.
- #181 (0fe22e1) landed: function nodes print `function + (%2, %3)` in the
  plan text. On the next rebase, regenerate plan-text snapshots rather than
  merging them. Display question for the owner (after the desc question):
  should `sort %a by %b`, `desc %a`, `asc %a` follow the new style, e.g.
  `sort (%a, by: %b)`?
- #184 (21ff704) landed: a function's `build` spans every node it builds
  other than its result (`call.set_span`, or cast/lift/apply_argument).
  `SortFunction` builds only its result `SortNode`; check on rebase, and
  give `desc`/`asc` the same care.
- #183 (255c60e) landed: the projection node is split into a struct node
  and a projection of one value. On rebase: `SortFunction` reads the
  `by:` struct's fields from the new nodes, and option 1 of the desc
  question (reading directions from the key's plan) recurses through
  struct nodes. Rebase once, before the desc commit, onto main with
  #181, #183, #184.
- #179 (9c48de2) landed: every call goes through `Builder._call` and one
  `_BuilderCall`; `call_parameters` replaces `bind_arguments` and
  `bind_scalar_arguments`; `Call.parameters` replaces
  `positional_arguments()`; `Function.signatures_parameters()` maps a
  positional-argument count to parameters (likely replaces `arities`).
  Adapt `ScalarFunction` (signature_for), the comparison functions and
  `sort` on the rebase before the desc commit.
- Awareness: a "generic signatures" session designs `count(list(T)) -> int`
  etc. Keep commit 1's mechanism as small as comparisons need; told the
  brief's author its scope (signature_for on whole element types, no type
  variables).
- Generic signatures session agrees: `signature_for` lands first with
  `Parameter[NqlType]`; keep the struct comparison branch as is (in effect
  `=(T, T) -> bool`), don't grow it; it moves onto constrained generics later.
- #180 (aeec946) landed: `ScalarFunction.build` has one path for any number
  of arguments; `check_signatures` takes `minimum`/`maximum`. Adapt commit 1
  (`signature_for`, `arities`) on the planned rebase.
- #186 (c161806) landed: `Parameter(...)` is keyword-only; every
  construction in the rebuilt commits passes keywords after the rebase.
- #182 (54fecf4) landed: `list(T)` type values; scalar-function errors now
  say `function '+' not supported for these types` (no `operator`/`unary`).
  Regenerate #155's snapshots and update the comparison error texts
  (`function '<' not supported for these types: field ...`) on rebase.
- Naming overlap: `ScalarSignature`, the type catalog session's
  `CallSignature` and main's `AggregateSignature` are one thing (the
  signature a call resolves to). The generic signatures session will
  propose one name, held by `FunctionNode` and `AggregateNode`. Don't
  introduce a new name: on the rebase, take the relayed name if it has
  arrived, otherwise keep `AggregateSignature`'s shape under a neutral
  placeholder and rename when it comes.
- #136 (b3f0ead) landed: `_pointwise` gone; `_apply_per_row(...,
  skip_nulls_and_errors=...)`; `is_optional_from` removed; aggregates,
  group and flatten of an optional list give null. Adapt the comparison and
  sort executor code on rebase. Owner question to queue (after the desc
  question): should `sort` of an optional list give null, as aggregates,
  group and flatten now do, instead of UnsupportedError?
- #135 (22e8c8d) landed: steps on an optional value skip null (a
  projection builds its body over `x!`; `optional_at` helper;
  `_check_step_input` removed). Adapt builder, executor kernels and
  optional-catalog snapshots on rebase; in the desc commit, check that the
  projection's new `x!` neither drops nor adds a direction. Note: `sort`'s
  `by:` over optional elements (`sort(rows, by: {k: 1})`) may now skip the
  null elements' keys; recheck the corpus results and the sort.md sentence.
- #190 (d971e3e) landed: `call_parameters` returns one parameter list per
  positional-argument count; `Call.parameters` -> `Call.parameter_names`;
  `positional_parameter`, `named_parameter`, `positional_parameter_count`
  moved to `signatures.py`; `check_signatures` requires same-arity
  signatures to name parameters alike. Owner decision: "parameter" (what a
  function declares) and "argument" (what a call writes) are both kept and
  used consistently; check the rebuilt commits' names and docstrings.
- Rule (rules PR #177): open a PR only when the owner asks for or confirms
  it; the owner saying something should be done is a topic to discuss. For
  this work: everything stays in #155; no other PR until the owner says how
  to split it.
- Rule (rules PR #177): report progress to the owner twice only, at the
  first progress and when fully done; no status replies for notifications,
  subagents or background tasks. Decisions still go to the owner. Pending
  owner question: desc inside a struct value, option 1 vs option 2.
- Rules PR #177 merged (ca9b04b): re-read AGENTS.md from main at the next
  rebase. Language pages never refer to docs/directions/ (check the pages
  the rebuilt commits edit). Update playground snapshots with a recent
  Node 22 (22.24 works; 22.12 fails 45 snapshot tests).
- #210 (1cdcce2f) landed: `xs->step` applies a step per element and gives
  one list, joining one level. Add a corpus case and a sort.md example of
  `sort` over `customers->orders` (no `flatten`). Builder's
  `_struct_projection`, `_value_projection`, `_projection` take `scope` and
  `context` without `input_lqp`; `Context.present_input` gives the input.
