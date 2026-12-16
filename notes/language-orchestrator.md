# Language orchestrator notes

Kept on the `orchestrator-notes` branch so a container reset doesn't lose them. Never merged.

## Active sessions
- type catalog (session_01K7W2LZuAuUzqxiPgZA4oyz): `list(int)` type function next, then explicit casts and generic signatures. Holds the follow-ups: walk per list level, `relative_field_type` rename, list literal common type.
- optional (session_01K7W2LYRi96B6ibEn8CZNc8): #135, #136, the `??` fix. Steps-on-optional design with the owner (prototype branch steps-on-optional-prototype). Builds on the projection node PR.
- projection node (session_01K7W2LZzf3yrh9mFFG1eVMn): split ProjectionNode into a value projection and a struct literal node. A pure refactor.
- semi-structured (session_01K7W2LZ8gEWW1p8MnvJW1at): #138 design notes.
- sort (session_01K7W2LYcAgrTabTHhVarpbP): #155 spike, being rebuilt by its own child (plan on branch sort-rebuild-plan).
- alignment (session_01K7W2LZXDoj4woxuwVzTbQL): alignment identity direction.
- Other orchestrators: web (session_01K7W2LYmQ4y7JdoJzxV98CZ), Rust port (session_01K7W2LZjAtXJefNyVxubmiK).

## Rules PR
- #177 (rules-plans-in-git) is open. #146 merged as 8b8e68e.

## Owner priorities (2026-12-08)
Optional values and `dynamic` come first: NQL must feel good with semi-structured types. Sort is next, because it adds ordering metadata to types. Recurse matters because the LQP may stop being a DAG; my recommendation, not acted on: a spike when a session frees up. Union and slices are backlog.

## Remind the owner
- When explicit casts merge: list literal follow-up 2, `[]::list(int)` giving `[]`.
- List literal follow-up 1, `[1, 2.5]` giving `[1.0, 2.5]`: the owner hasn't said who does it. I recommended the type catalog session.

## Leftover work, no session
- Integer indexing, punted by the owner. Direction: "Integer indexing (Agreed)" in docs/directions/2026-11-10-language-evolution.md. Build fresh on main, with #83 as a reference only. Mint like `single` with `with_fresh_first_lists(t, Minted.PICKED)`. Open decisions for the owner: go-ahead on the feature; whether an index out of range is an error or a null `T?` (recommend null); whether names in the index resolve in the filter's scope or where the bracket is written (recommend where written).
- Tighter LQP node checks, now that one check covers a whole type. Check with querydiff.
- A querydiff generator for the optional catalog. Who takes it is unanswered.
- Compound boolean asserts in lqp/__init__.py: split them when a PR next touches those nodes.
- querydiff's `single` production gives a value for only 519 of 4,714 queries; filter on key equality more often.
- AggregateNode trusts `signature_for` in two cases. Revisit if a rewrite builds AggregateNodes.
- One equality and one order for the type catalog (core review finding 7).
- Core review leftovers: a function's arguments as a struct (brief it when sort or prefix starts), group, the oracle, refactors, small language items, docs.
- Orphaned #95 and #96. When #96 rebases, its smoke steps drop login handling (#165).
- Test restructure backlog (#141): sort ERROR_QUERIES into families; standalone query tests into families; own-catalog tests into families; fold the overlap of test_parser and test_type_spans; rename test_annotator to mirror builder.py.

## Branches the owner deletes by hand
single, aggregate-signature, type-walk, type-walk-single, type-helpers, nested-list-types, list-literal, split-types-module; row-access* only on the owner's word.

## Rule ideas the owner hasn't answered
- From `single` (#91): draft a feature PR and stop porting it while refactors of its code are queued; one settled Fable recommendation before proposing an API change; node invariants assert specific properties, not a rerun of the typing; every example shown to the owner is run.
- Older: optional session (lead with the core idea; a temporary restriction beats a stopgap; the querydiff generator changes with the language); #153 learnings; slicing learnings; core review learnings.
