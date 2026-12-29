# Language orchestrator notes

Kept on the `orchestrator-notes` branch so a container reset doesn't lose them. Never merged.

## Active sessions
- type catalog (session_01K7W2LZuAuUzqxiPgZA4oyz): `list(int)` type function next, then explicit casts and generic signatures. Holds the follow-ups: walk per list level, `relative_field_type` rename, list literal common type.
- semi-structured (session_01K7W2LZ8gEWW1p8MnvJW1at): #138 design notes.
- sort (session_01K7W2LYcAgrTabTHhVarpbP): #155 spike, being rebuilt by its own child (plan on branch sort-rebuild-plan).
- alignment (session_01K7W2LZXDoj4woxuwVzTbQL): alignment identity direction.
- Other orchestrators: web (session_01K7W2LYmQ4y7JdoJzxV98CZ), Rust port (session_01K7W2LZjAtXJefNyVxubmiK).

- generic signatures (session_01K7W2LYRTWAw4Mqrdh197F4), child of the type catalog session: count(list(T)) -> int, single(list(T)) -> T, one declaration per aggregate. Overlaps sort's declarations (told sort) and "one equality and one order".
- explicit casts (session_01K7W2Lb2NmdzxS6xxNX25BM), child of the type catalog session: DONE 2026-12-27, all merged (#193, #195, #194, #204, #192, #205 = 7e35b98f). The type catalog session asks the owner before archiving it. Web #203 must carry over the "Casts" tour step.

- flat paths (session_01K7W2LbFEBXWUjPdJbu65sH): draft PR #207, branch flat-paths.
- Operators between two lists: held by alignments (branches lift-regroup-mints-alignment, share-repeated-lifts, pointwise-between-lists; plan on elementwise-lists-plan). Waits for the owner on the PR split. flat paths reports (2026-12-28) that the owner wants it next, for `sum(price * quantity)` in group's `into:`. Proposed order: lift fix now, operators after #207.
  - When #207 merges, tell alignments: `customers->orders->x + customers->orders->y` has two alignments, because each path mints its own joined list; pairing them needs equal nodes to be shared. `price * quantity` in `into:` is not affected.
  - When #207 merges, tell semi-structured: `.` on a list is an error, while the type catalog and casts direction page has `d.items.v` reading through JSON arrays.
  - #210 (`->`, a step whose results go into one list) merged as 1cdcce2f; told alignments, sort, semi-structured, web. #207 (list paths written with `->` in tests, docs, site) merged as e2863b98; told web and generic signatures. Next: #211 (`.` on a list is an error; then every open PR's queries need `->`).
  - Rules PR to propose once #211 merges: AGENTS.md "Nothing flattens a nested list except `flatten`…" is false since #210 (a `->` step joins one level), and its part about `.` changes with #211. Needs the owner's go-ahead.
  - #209 (FlattenNode joins a given number of axes), split off #207, merged as a06247b. flat paths keeps working; don't archive it.

## Under discussion with the owner
- Nested lists (2026-12-27): owner leans to keeping them, because valid JSON has them ("we should probably keep support for them"). Expects list gotchas to trip new users, agents included.
- A separate list step: `.` would no longer step into lists; `:` or `[].` would. Open in the semi-structured session (it recommends yes, for the whole language). My addition, put to the owner: with `[].`, a path gives one list however many `[]` it has (`customers[].orders[].status` flat, `customers[].(orders[].status)` nested), which amends "only `flatten` flattens". Fixes the one silent gotcha found on main: `customers.{name, n: count(orders.items)}` counts orders, not items. Decide before the guided tour and sort teach more paths.
  - Two decisions, not one: (1) the list step itself; (2) whether a path with several gives a flat or a nested list. Flat also drops "steps group from the right" (steps.md: `x.s.t` is `x.(s.t)`).
  - Settled with semi-structured: no bare names over semi-structured data; `events.id` and `events.(it.id)` work, `events.(id)` doesn't.
- `union` and `map` types, with `json.value` replacing `dynamic`: owner likes it, a path to consider, not decided. Affects type catalog and generic signatures (not told yet). `union(…)` would share its name with the planned table function.

## Rules PR
- None open. #177 merged as ca9b04b; #199 (Rust port rules) was reverted by #201: Rust content must not land on main (owner). The next rule needs a fresh branch and PR, after checking that no other orchestrator has one open.
- Rust port rules live only on the rust-port branch (#202). Send any rule about the port to the Rust port orchestrator, never to the main rules PR.

## Settled
- Negative number literal: owner dropped it (2026-12-21); `-` stays a prefix operator, `(-1)::text` for casts.

## Owner priorities (2026-12-08)
Optional values and `dynamic` come first: NQL must feel good with semi-structured types. Sort is next, because it adds ordering metadata to types. Recurse matters because the LQP may stop being a DAG; my recommendation, not acted on: a spike when a session frees up. Union and slices are backlog.

## Remind the owner
- Second pass over the direction docs, after a few more PRs merge (owner deferred, 2026-12-18): there, decide whether implementation pages may link to direction pages (docs/implementation/alignments.md links the alignment identity page), and whether check_docs.py rejects language->directions links.
- List literal follow-up 1, `[1, 2.5]` giving `[1.0, 2.5]`: the owner hasn't said who does it. I recommended the type catalog session.

## Leftover work, no session
- Optional values DONE (#185, #136, #135 = 22e8c8d); optional session archived 2026-12-18 (it reported unpushed work on branch specify-nql-types; unarchive if needed). Its leftovers:
  - `??` alignment bug: `s ?? {g: five, marks: xs}` fails because `??` compares operand alignments; a right-hand struct built from other sources doesn't match. Decide: compare up to alignment, mint or lift. Docs: resolving-optional-values.md, cardinality spec. Candidate: alignment session.
  - `group` with an optional key: `group(marks.{m: it}, by: {m})` became an error with #135. Owner decision whether group accepts an optional key.
  - `_apply_per_row` refactor: null/error checks duplicated in depth==0 and depth>0 branches; one block under `if depth > 0 or skip_nulls_and_errors:`. Owner didn't answer on #136. Low priority.
  - Language change B (`.?` binds an optional as is) possible later.
  - Branch steps-on-optional-prototype: design notes; owner deletes when done.
- From #185 (`??`/has_value/`!` on a list's optional elements, merged 5948ee9): `??` with a list fallback (`marks ?? xs`) is "not supported yet" by owner decision, pairing open for later; tests/conftest.py `assert_equivalent` can't state an equivalence where both sides raise (`marks!` ≡ `marks.(it!)`); querydiff's generators never apply `??`/has_value/`!` to a list of optional elements (the #185 ad-hoc generator, 18,060 queries, could be folded in); docs/language/syntax-summary.md 22-24 still say `T? → T` only. Owner updates the type-catalog direction page (lines 318, 325) themselves.
- GroupFunction.build is too long (owner draft comment on #183, undecided). Proposal from the projection node session: split into `_group_input(call)`, `_check_key_names(call, key_lqp, input_lqp, input_struct)`, `_into_fields(call, group_key_lqp, group_value_lqp, value_type, key_names)`; build keeps ~80 lines. Pure refactor. Owner decided group keeps its `{}` special cases.
- The owner's own pending draft review on #183 (id 6372443006) is still pending; only the owner can discard it.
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
- Docs out of date since #172 (reported by the Rust port, confirmed on 421bec8): invariants.md item 3 and execution.md "Values are row-major" say the scalar kernels walk their operands' lists; the `ScalarOp` docstring says an implementation takes one element and the executor applies it pointwise. Fix with the second docs pass or the next PR that touches the executor.
- Struct type notation. Owner (2026-12-27, via semi-structured): "We'll never have this syntax: either `list(struct(id: int))` or possibly also handle `list({id: int})`, but not `struct{...}`." #138's page is done; the type catalog session was told about its direction page. No session: the language pages (data-model, structs, optional-values, aggregates, field-access, error-propagation), and the type display (result and hover types print `struct{...}`; changing it regenerates snapshots and is a display change the owner confirms). Open: whether the internal `struct{...} @ (A,)` notation in docs/implementation changes too. Do after #192 and #203 land, to avoid snapshot conflicts.
- From explicit casts (each checked by it on main, 2026-12-27):
  - Conversions from `text`, and from `float` or `timestamp` to `text`: blocked on the owner: which spellings are accepted ("inf", "1e3", "+5", "007", "1_000", "True"), "Exact text forms" in the casts direction page.
  - `[]::list(int)` as a typed empty list: decided by the owner, not designed (the builder visits the operand before it knows the target).
  - `[1, 2.5]` as `list(float)`: decided, independent of casts.
  - Error wordings not settled with the owner: "'int' is not optional, but found null", "cannot cast 0.5 to int", "no conversion from X to Y" (prints a table's whole struct type).
  - A cast's target may read neither data nor its row; relaxing it naively is unsound. Only if someone hits it.
  - Implicit cast over 1,000 lists of 1,000 ints: 0.75s to 1.6s; the owner accepted the last step.
  - Minor docs: group.md "there are no scalar functions yet"; scope.md doesn't mention `Scope.context_inputs`.

## Branches the owner deletes by hand
rules-plans-in-git, explicit-casts, cast-conversions, one-cast-rule, explicit-casts-old-prototype, cast-syntax, bang-is-a-cast, cast-node-depth, single, aggregate-signature, type-walk, type-walk-single, type-helpers, nested-list-types, list-literal, split-types-module, projection-holds-one-value, projection-holds-one-value-notes (holds the decisions log); row-access* only on the owner's word.

## Rule ideas the owner hasn't answered
- From explicit casts: (a) before implementing, a reviewer judges only the design: what each abstraction is, its name, package and dependencies, and what in it is specific to this feature. Owner: "I honestly don't understand how it passed any high-level review". (b) Push the PR the owner is waiting for before restacking the ones above. Owner: "Did you push #204? Or are you blocking on non-blocking work?" (c) Split out a separable refactor before asking for review. (d) When a special case moves onto a shared path, test it with nulls and error values inside the value. (e) Site: owner: "This isn't worth mentioning as future work, too minor"; "Let's not list all individual conversions".
- From #188: re-read the owner's pending review right before merging, not only when the owner points at it.
- From optional (#135): screenshots of a PR are the views web/AGENTS.md lists as affected, before from origin/main and after from the branch (others only on top); a second worktree with hard-linked node_modules (`cp -al`) runs `next dev`; GitHub won't reopen a closed PR whose branch was force-pushed after closing (push old head back, reopen, force-push).
- From #185: on an empty HTTP 500 from the merge call, check the PR is still unmerged and retry after a few minutes (auto-merge refuses a full description body, 413); /ship passes the squash body from the description file, never from the PR; web/AGENTS.md screenshot rule: a worktree with its own `npm ci` can run `next dev` on another port (symlinked node_modules fails).
- From the projection node (#183): when the owner questions a special case, first say why it exists and show the smallest change that removes it with existing mechanics, before any redesign; threads of the owner's own pending review, answered in chat, don't block a merge the owner approved (report them as pending); a change to a node's slots or edges takes a screenshot of a plan graph where an edge loops around a subtree.
- From `single` (#91): draft a feature PR and stop porting it while refactors of its code are queued; one settled Fable recommendation before proposing an API change; node invariants assert specific properties, not a rerun of the typing; every example shown to the owner is run.
- Older: optional session (lead with the core idea; a temporary restriction beats a stopgap; the querydiff generator changes with the language); #153 learnings; slicing learnings; core review learnings.
