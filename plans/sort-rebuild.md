# Brief: rebuild PR #155 (sort) on main

This branch, `sort-rebuild-plan`, holds only this brief; it is never merged.

## The task

The owner asked: rebuild PR #155 (branch `sort-prefix-spike`, a draft) on the latest
`origin/main`, with a clear commit structure: the comparisons change as the first commit,
then the remaining commits, each of which could be its own PR. The owner will then review
#155 and say how to split it into PRs. Do not open new PRs; reuse #155 (force-push its
branch: this work owns it). Update #155's title and description to match the new
contents. Read `AGENTS.md` on main first and follow it: it governs commits (authored by
the repo owner, no attribution lines), pushing (explicit refspec, `--force-with-lease`,
check with `git ls-remote`), reviews (Fable subagents, rounds until clean), tests, docs
and how to talk to the owner (TL;DR first, one decision at a time, questions in plain
text only, never interactive prompts or WrapUp `ask`/`actions`). Commit plans and notes
you write to git as you go (this branch, or the work branch), never only to the
scratchpad: a container reset lost the first version of this plan.

The spike's code (before main's refactors #169-#176) is on `sort-prefix-spike-archive`
(39da279). It is a reference to port, not to rebase: main now has nested list types
(`ListType`), operators as scalar functions (`ScalarFunction`), one `FunctionNode` for
scalar calls, and types as values. `prefix` is deferred by the owner: leave it out of the
rebuilt branch (it stays on the archive branch).

The design and the owner's decisions are in the direction page on #155:
`docs/directions/2026-12-05-sort-and-prefix.md` at `origin/sort-prefix-spike` (cd6b7d5).
Decisions marked **Decided** are settled; the rest of that page is the spike's.

## Owner decisions (settled)

Comparisons (direction page decisions 25-28):
- One order for `<` and `sort`. The type catalog says which primitives are ordered and
  how. `<`, `<=`, `>`, `>=` work on every ordered primitive (`"Z" < "a"` and
  `false < true` are `true`), and `sort` uses the same order.
- Values compare only when they have the same type. A struct type includes its field
  names, their types and their order. Structs of one type compare field by field, with
  `<` as with `sort`: one way to compare values.
- A comparison with a null operand gives null, as every operator does. `sort` adds one
  rule of its own: null after every present value.
- Null fields in a struct comparison: for `<`, `<=`, `>`, `>=`, the first field decides
  unless its two sides are equal, then the next; a null field reached before the result
  is decided gives null. For `=` and `!=`, a field that differs decides, wherever it is:
  `{a: null, b: 1} = {a: 6, b: 2}` is `false`, as `null = 6 and 1 = 2` is.

Ordering (decision 4): ints, floats, text, bools and timestamps are orderable, and so are
structs whose fields are all orderable; lists are not. Type catalog defaults: ints and
floats by value, text by code point, `false` before `true`, timestamps in time order, NaN
after every float.

`sort` (decisions 5, 6, 9, 10, 21): `sort(x, by: {…})` reorders the immediate elements of
`x` once per row of the enclosing context `K`; elements may be lists (a list moves
whole). `by:` takes only a struct for now (anything orderable later), may start with a
binder like `group`'s, and is evaluated once per immediate element of `x`. Without
`by:`, the key is the element itself. A computed field needs a name. The sorted list
mints a fresh alignment. The sort is stable. A key that is an error value makes that
row's sorted list that error. Optional elements sort, null last; optional lists are
unsupported.

Directions (decisions 15, 18, 22, 23, 24): a direction belongs to a list. `desc(xs)` /
`asc(xs)` set it (they do not flip it). Only `sort` reads it (`max(desc(xs))` equals
`max(xs)`). It is kept by what gives back the list's own elements: filter, `!`, `sort`'s
output, `single` for the lists inside the element it picks, `desc(xs).(it)`, names,
pipes and binders. It is dropped by values computed from the elements (every operator,
field access, struct projections and literals, anything built per row of a marked list)
and by what removes or concatenates lists (aggregates, `flatten`, list literals,
`group`). `desc` takes a list of orderable values that are not lists; `desc(1)` at top
level is an error; inside a projection a per-row value marks the list of the rows
(`transactions.(desc(amount))` equals `desc(transactions.amount)`). Display: LQP text
`sort %a by %b`, `desc %a`, `asc %a`; type text `A[desc]` (`A[desc]?` when optional);
plan-graph kinds `sort`, `desc`, `asc`. A struct projection's type does not show the
direction of a per-row field; a field that holds a list shows that list's direction.

Still open (do not decide; ask the owner when you reach it):
- Whether a `desc` on a field inside a struct value counts (blocks only the desc/asc
  commit). The spike: it does not count, and an outer `desc` reverses the whole struct
  comparison; keep that unless the owner decides otherwise.
- Whether `min`/`max` use the same order (and so work on text, bool, timestamps,
  structs). A language convenience: show the owner the queries before doing it.

Implementation choices already made by the previous session (not owner decisions;
reviewers may question them): NaN equals itself and sorts after every other float, in
`<`/`=` too (a total order, as Postgres); list the changed results in the PR. Timestamps
compare as their ISO text, which is how they are stored today.

## Commits, in order

1. **A scalar function gives its signature for its arguments' types** (refactor, no
   output change). Today a `Signature`'s parameters are `PrimitiveType`s and
   `FunctionNode` asserts its signature is one of its function's declared signatures and
   that `argument_elements == signature.parameters`. Follow main's aggregate precedent
   (`Aggregate.signature_for(element, type_catalog)` returning an `AggregateSignature`
   with whole types; `AggregateNode` does not re-check a declared list). Relax the
   invariants accordingly; keep `choose_signature` and implicit casts for primitives.
   Compare the playground outputs on main and the branch for every query in
   `python/tests` and the web example files (AGENTS.md "Refactors go first").
2. **Comparisons on every ordered primitive.** The type catalog declares each
   primitive's order (name the fact once, e.g. an order the catalog gives per primitive,
   not three meanings of "key"). `<`, `<=`, `>`, `>=`, `=`, `!=` work on every ordered
   primitive through that order; `1 < 1.5` keeps its implicit cast. An orderability check
   (`bool` is the language's and ordered; `type` is not ordered; a catalog primitive may
   be unordered) lives here, taking the type catalog. Changes: `"a" < "b"`,
   `true < false` move from error to result (they are in the errors family,
   `python/tests/queries.py`); `=` on timestamps is new
   (`tests/functions/test_default_catalog/test_scalar_ops.py` asserts there is none);
   NaN results change. Teach the querydiff generator (`tools/querydiff.py`, which
   compares only numbers) text, bool and NaN comparisons. Docs: `operators.md`,
   `primitives.md`. Site: tour, Language page, roadmap (a new capability).
3. **Comparisons on structs.** Same-type structs, field by field, null rules as decided.
   Struct operands are the same type with `?` removed at every level (as `common_type`
   does for list literals): `people.{age} = {age: 36}` (`int?` against `int`) must work
   as `age = 36` does; the result is `bool?` when any level is optional, so the
   `FunctionNode` optional-output rule must allow it. `{a: 1} = {a: 1.0}` stays an
   error (D26; the casts corpus lists it). A struct with a list field is an annotation
   error. `_pointwise` screens only top-level null/error elements; the kernel handles
   null, error and nested-struct fields itself. querydiff learns struct comparisons
   (optional, nested and list fields).
4. **sort (ascending).** `SortNode(input, key)` holding the same order as commits 2-3
   plus null last; `SortFunction` with `by:` through `group`'s `apply_argument`, whose
   context becomes the step context one axis past `K` (a no-op for `group`; say so);
   `by:` needs a new `Default` that `sort` lowers itself (the key is the element).
   Executor `_sort` (stable; key error fails that row's list). Display: LQP text and plan
   graph (ask the owner to confirm display, AGENTS.md). Docs: rewrite
   `docs/language/sort.md` (`desc` stays under "Not implemented yet"), `ordering.md`
   (`sort` no longer gives an `ordered_table`), the `by: name` examples in `pipe.md`,
   `syntax-summary.md`, `slices.md`, `prefix.md`,
   `docs/implementation/worked-examples.md`, the README line. Site: tour, Language page
   (`web/components/LanguagePage.tsx` says `sort` gives an `ordered_table`), roadmap,
   web examples using `by: name` / `by: desc(x)` rewritten to `by: {…}` where they run.
   querydiff generator learns `sort`.
5. **desc and asc.** The direction on the list type and on `Axis` (no default: every
   construction states it), or every `wrap(…, cardinality_of(t))` drops it, including
   where it must be kept (filter, `present_at`, `with_fresh_first_lists`,
   `effective_field_type`). Decide and say whether `same_type` compares it.
   `DirectionNode(input, descending)`, `desc`/`asc`, keep/drop rules (the step context
   of a projection or `by:` is ascending), `sort` reading the input's and each `by:`
   field's direction. Docs and site for `desc`.
6. **Direction page**: `docs/directions/2026-12-05-sort-and-prefix.md` trimmed to what
   still guides upcoming work (the owner OK'd editing it in #155). No code or test refers
   to any page in `docs/directions/`.

## Tests

The spike's `tests/functions/test_sort_prefix_spike.py` is not ported as one file. Queries
go into families in `tests/queries.py` with snapshot tests in
`tests/planner/snapshot/test_<family>.py`; unit tests mirror the source tree
(`tests/exec/test_executor/`, `tests/types/test_<module>.py`). Use data of varying sizes
with an empty element, ties (stability) and null keys; `courses.lectures` (always three
lectures) cannot tell a per-row sort from a wrong one. `transactions` is not in
`tests/catalogs.py`; add data there if needed.

## Known siblings to report, not to do

- `group` key equality uses Python equality (`_frozen` in `executor.py`); after commit 2
  `=` differs from it for NaN. Record as a follow-up for the orchestrator unless the
  owner says otherwise.
- `min`/`max` use Python `min`/`max` (see the open question above).

## Process

Plan review by a fresh Fable subagent before implementing (this plan was reviewed once;
its findings are folded in above), implementation review per commit area until a round
is clean, then report to the owner in your session. When done, hand over to this
brief's author session (`session_01K7W2LYcAgrTabTHhVarpbP`) by `send_message`.
