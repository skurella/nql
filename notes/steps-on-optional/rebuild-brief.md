# Brief: rebuild PR #135 on the agreed design

Given to a Sonnet subagent on 2026-12-16. The owner decided to do everything
(the old #135 and #136) in PR #135, rebuilt on the prototype's design.

## Goal

Turn the prototype into a complete PR: steps on an optional value, and
aggregates, group and flatten of an optional list. Work in the worktree
`/home/user/nql-135r` (local branch `optional-skip-null-rebuild`, on
`origin/main` 255c60e plus the prototype commit). Commit there as you go;
do not push, do not touch any other worktree or branch.

## The design (settled; do not re-argue)

Read `notes/steps-on-optional/decisions.md` and `fable-report.md` on branch
`steps-on-optional-prototype` (`git show steps-on-optional-prototype:notes/...`).
In short:

- A step on one optional value per row of `K` reads it as `x!` (an
  `AssertPresentNode`, same plan text as a written `!`, spanned like the
  step's source) and ends in the step's `ProjectionNode`, which has
  `skips_null=True`: null where its input is null, whatever the value holds.
- `x.f` stays a field access. Lifts in the body use `x` as their donor.
- A step on an optional list adds no node: the context keeps the optional
  axis. Filter, group, flatten and aggregates give null for a null list;
  group, flatten and aggregates of an optional list type their output
  optional.
- `projected_value` in `nql/functions/declarations.py` does not look through
  a projection that skips null.

## What to add (the prototype has none of it)

Use the old PRs as a source of tests and site changes, adapted to main:
old #135 is local branch `skip-null-main` (base 39ff621), old #136 is
`functions-null-main` (on top of it). `git diff 39ff621 skip-null-main` and
`git diff skip-null-main functions-null-main` show them. Their
`assume_present` / `restore_null` machinery is gone by design: do not port it.

1. Tests. Port the step query family (`OPTIONAL_STEP_QUERIES` and
   `tests/planner/snapshot/test_optional_steps.py`) and #136's queries into
   `python/tests/queries.py`; a `Queries` family needs a name (see existing
   families). Node tests for the new `ProjectionNode` invariants and for
   group/flatten/aggregate of an optional list (update
   `tests/planner/lqp/test_nodes_optional.py`). Executor tests for the
   skipping projection and the null-list rules. A hover (type span) test
   over optional values like old #135's `test_typed_spans_over_optional_values`.
   Regenerate stale snapshots with `--snapshot-update` only after reading
   each change; every changed snapshot must be explained by the design.
2. Plan display. Plan text prints `skips_null` at the end of the projection
   line (provisional: the owner has not confirmed it). Export the flag as a
   raw fact in `nql/tooling/plan_graph.py` and show it in the web plan graph
   the same way; keep the change minimal and list it as an open question.
3. Query generator. Port old #135's `python/tools/querydiff.py` change that
   generates random queries on the optional catalog too.
4. Docs. Change only statements the PR makes false or newly true:
   the implementation pages (`docs/implementation/lqp.md`, `invariants.md`,
   `operator-cardinality.md`, `scope.md`, `execution.md` where relevant) and
   the "not implemented yet" lists on the language pages
   (`optional-values.md`, `error-propagation.md`, `field-access.md`,
   `aggregates.md`, `group.md`, `flatten.md`). Code and tests never refer to
   dated design docs.
5. Site. Per `web/AGENTS.md`: the language tour example (old #135/#136 had
   one), the Language page's planned features and the landing roadmap;
   regenerate the playground snapshot rather than merging it.

## Rules

Follow `AGENTS.md` and `web/AGENTS.md`. Commit author is
`Seb Kurella <sebastian.kurella@gmail.com>` (pass `-c user.name -c
user.email`), with no attribution lines or trailers in messages. Run
`uv sync --extra dev` in `python/` first. Before finishing, the full chain
must pass: `uv run ruff check . ../web/python && uv run ruff format --check
. ../web/python && uv run pyright && uv run pytest -q`, plus the web tests
`web/AGENTS.md` names. Then run `uv run python tools/querydiff.py compare
origin/main --generated 20000 --numeric 5000 --seed 3` and report every
difference kind with examples; any ok -> error or changed value of a query
that worked on main is a bug to fix or report.

## Report

What you changed per area, the querydiff summary, anything you could not
do, and every choice the design did not settle (as a question, not a
decision).
