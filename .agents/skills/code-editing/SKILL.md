---
name: code-editing
description: Conventions to follow when writing or editing code in this repo.
---

# Code editing conventions

## Naming

- **Do not use abbreviations.** Prefer `left_type` over `lt`, `right_type` over `rt`, `field_type` over `ft`, `field_definition` over `fd`, `operator` over `op`, and `cardinality` over `card`. Single-letter loop variables (`f`, `i`) are acceptable only when the surrounding code makes the referent obvious and the scope is tiny (a few lines). Established domain words (`expr`, `obj`) are fine.

## Refactoring scope

- **Prefer the cleaner shape when local patches expose a deeper mismatch.** If a small edit would preserve parallel mechanisms that should clearly be the same idea, make the deeper scoped refactor instead. Keep the blast radius bounded to the mechanism at hand, but do not leave awkward adapter state or duplicate context plumbing just to minimize line changes.

## Imports

- **Import internal modules as modules, not their contents.** Use `from nql.planner import lqp`, `from nql.planner import ast`, `from nql import types`, then reference names as `lqp.LQPNode`, `types.IntType`, etc. Do not unpack with `from nql.planner.lqp import BinaryExprNode, ...` or `from nql.types import IntType, ...`.

## Debuggable lines

- **Split nontrivial pipelines across named locals.** Avoid packing several meaningful operations into one expression such as `Executor(catalog).execute(Builder(annotator).build(node))`; bind the intermediate values (`builder`, `lqp_root`, `executor`, `result`) so failures and debugger stops have useful names. Fluent APIs are fine when the chain is the API's idiom, but ordinary construction/parsing/building/execution steps should be one responsibility per line.
