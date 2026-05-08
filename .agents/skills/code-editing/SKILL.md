---
name: code-editing
description: Conventions to follow when writing or editing code in this repo.
---

# Code editing conventions

## Naming

- **Do not use abbreviations.** Prefer `left_type` over `lt`, `right_type` over `rt`, `field_type` over `ft`, `field_definition` over `fd`, `operator` over `op`, and `cardinality` over `card`. Single-letter loop variables (`f`, `i`) are acceptable only when the surrounding code makes the referent obvious and the scope is tiny (a few lines). Established domain words (`expr`, `obj`) are fine.

## Refactoring scope

- **Existing structure first.** Before changing a test or implementation pattern, inspect the surrounding file and at least one nearby analogous file if one exists. Prefer the pattern already used there, including naming, parameterization style, fixture shape, and snapshot identity conventions.
- **Preserve exposed signal.** When refactoring tests, preserve the information the current layout exposes. For snapshot tests, prefer parameter values that make snapshot names reveal the input/query unless the surrounding code already uses semantic ids. Do not add `pytest.param(..., id=...)` just to preserve old test names without checking whether the snapshot file benefits from showing the raw input.
- **Explain new patterns before editing.** If you introduce a new local pattern, say why the existing one does not fit before making the edit.
- **Prefer the cleaner shape when local patches expose a deeper mismatch.** If a small edit would preserve parallel mechanisms that should clearly be the same idea, make the deeper scoped refactor instead. Keep the blast radius bounded to the mechanism at hand, but do not leave awkward adapter state or duplicate context plumbing just to minimize line changes.

## Imports

- **Import internal modules as modules, not their contents.** Use `from nql.planner import lqp`, `from nql.planner import ast`, `from nql import types`, then reference names as `lqp.LQPNode`, `types.IntType`, etc. Do not unpack with `from nql.planner.lqp import BinaryExprNode, ...` or `from nql.types import IntType, ...`.

## Debuggable lines

- **Split nontrivial pipelines across named locals.** Avoid packing several meaningful operations into one expression such as `Executor(catalog).execute(Builder(annotator).build(node))`; bind the intermediate values (`builder`, `lqp_root`, `executor`, `result`) so failures and debugger stops have useful names. Fluent APIs are fine when the chain is the API's idiom, but ordinary construction/parsing/building/execution steps should be one responsibility per line.
