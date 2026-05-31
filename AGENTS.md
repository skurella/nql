# AGENTS.md / CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) and Codex (Codex.ai/code) when working with code in this repository.

## Repo layout

- `docs/query-language.md` — language specification (working doc; aspirational, ahead of impl).
- `docs/scope.md` — **authoritative spec** for the scope / name-resolution model. Both `annotate` and `execute` follow it. Read this before touching either.
- `docs/lqp.md` — **authoritative spec** for the LQP shape (single-tier DAG with access nodes for destructuring). Read this before touching `lqp.py`, `lqp_builder.py`, or `executor.py`.
- `docs/types.md` — type syntax as expressions, types as first-class `TypeType` *values* (cardinality-bearing; serialized to JSON as their canonical NQL string via `render_type`), the alignment-free `TypeValue` IR, and `parse_type` / `lower` / `abstract` / `render_type` in `nql/type_syntax.py`.
- `python/` — the only implementation. All commands run from there.

## Collaboration discipline

- When the user asks to suggest, propose, discuss, think harder, or otherwise requests a decision point before implementation, stop after presenting the recommendation. Do not modify files, regenerate snapshots, or run implementation steps until the user explicitly approves that plan.
- When asked to reduce duplication or reshape existing code, first identify the existing local pattern and preserve the useful signal it exposes, especially test names, snapshot names, and query/input visibility.
- This is a POC, not a compatibility-maintained library. Prefer clean direct changes over compatibility shims or transitional adapters unless the user explicitly asks for a migration path.
- **This work builds foundations, not point-fixes.** The current line of work lays down primitives for features that are coming (e.g. `::`, `typeof` / reflection, nullability). Keeping a diff small is good, but never by writing code we'll soon delete or by making a representation/interface decision we'll soon revert. When choosing how to represent or expose something, pick the shape the *upcoming* features will want — the durable one — even if nothing fully consumes it yet. "Minimal" means minimal *surface*, not minimal *foresight*.

## NQL is not SQL (load-bearing)

NQL's data model **nests**: a struct field can be a table, a query
can convert table↔struct-of-slices, and a projection produces a
struct that can in turn be the input to another projection. This
breaks SQL planner conventions — the standard `Rel`/`Plan` +
`Expr`/`Rex` two-tier split inherits from SQL's syntactic
expression/relation partition, which NQL doesn't have. When
reasoning about LQP design or optimization, don't lift assumptions
from Calcite/Postgres/DuckDB/Substrait without checking they
survive nesting. `docs/lqp.md`'s "Caveat: NQL is not SQL" section
expands on this.

## Common commands

All run from `python/`:

```sh
uv sync --extra dev                 # one-time setup (Python 3.12+, uv required)
uv run pytest -q                    # full test suite
uv run pytest tests/test_annotator.py::test_chained_projection   # single test
uv run ruff check . && uv run ruff format --check .
uv run pyright
```

The conventional pre-commit verification is:

```sh
cd python && uv run ruff check . && uv run ruff format --check . && uv run pyright && uv run pytest -q
```

## Architecture

Pipeline: **parse → annotate → build LQP → execute.**

- `nql/planner/parser.py` (+ `grammar.lark`) — Lark grammar to AST in `ast.py`.
- `nql/planner/annotator.py` — type-checks the AST. `visit(node, scope) -> NqlType`. Records side-tables keyed by `id(node)`: `types` (every node's inferred type), `resolutions` (tagged `SiblingResolution` / `InputResolution` per name reference, see `nql/planner/scope.py`), `star_expansions` (the names a `*` expands to).
- `nql/planner/lqp_builder.py` — converts the annotated AST into the LQP (`lqp.py`). Single-tier DAG per `docs/lqp.md`: sibling refs lower to direct edges, references that cross a projection's input frame lower to a `FieldAccessNode`. `build` and `_field_access` are memoized; producing the *literal AST-built form* with no optimization passes (static-shortcut/CSE are deferred).
- `nql/exec/executor.py` — walks the LQP and produces a Python value. `Value` and operator dispatch live in `nql/exec/values.py` and `nql/exec/ops.py`. A type used as a value stays structured (a `TypeValue`); `nql/exec/serialize.py` (`value_json_default`) renders it to its canonical NQL string at the JSON boundary — the single Value→JSON path, used by both the tests and the web bridge.

### Scope model (load-bearing — see `docs/scope.md`)

- **Scope is a stack of frames; it flows down only.** `visit` returns a phase-specific result (type at annotation, value at execution); it never returns scope.
- A struct literal extends scope with one growing frame. A projection extends with **two** frames: an `input_frame` derived purely from the input expression's result (`StructType.fields` at annotation; the produced dict at execution), plus a growing `output_frame`.
- Names do **not** walk through projection boundaries. `{x:1}{a: x+1}{b: x}` is an annotation error — `x` is not in scope inside the outer projection. This is enforced at annotation, not at runtime.
- Forward references inside a body fail by construction: a frame contains only entries whose phase has completed, and siblings see each other via in-place mutation of a shared frame reference.
- `BareField` / `Star` resolve only against the projection's `input_frame` (structural lookup). `ComputedField` and `FieldRef` walk the full scope.

The annotator and executor are intentionally structurally identical — when changing one, mirror it in the other or you'll re-introduce the runtime/annotation skew that `docs/scope.md` exists to prevent.

### Out of scope today

Tables, `ordered_table`, relationships / `.rel`, richer `*` semantics beyond skip-already-seen, and frame aliasing / qualified lookup (`combined.all_time_best`) are described in `docs/query-language.md` but **not implemented**. `docs/scope.md` covers struct-typed inputs only.
