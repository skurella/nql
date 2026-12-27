---
description: Merge PRs the orchestrator listed as ready, hand over and archive their sessions
argument-hint: <PR numbers, or "all">
---

The owner approves merging these PRs: $ARGUMENTS ("all" means every PR in your latest "Ready to merge" list).

For each PR:

1. Check the PR is ready (CI green, description final, up to date with its base branch), then merge it yourself: the PR title plus ` (#N)` as the commit title and the description verbatim as the body. Squash-merge it, unless it is a catch-up into `rust-port`, which gets a merge commit (AGENTS.md, "The Rust port"). A child session cannot merge on approval relayed from you.
2. Relay the merge to the children it affects, per AGENTS.md.
3. Ask the owning child for its handover ("A finishing child hands over"): leftover work with enough context to brief a new session, learnings that should change the rules, and whether it is still handling other work.
4. When the handover arrives: add rule-worthy learnings to the open rules PR of the branch they apply to, `main` or `rust-port` (opening one if none is open) and list them for the owner; list the leftover work with a suggested next step for each; then archive the child session, unless it said it is still handling other work.

If a PR can't be merged (CI red, conflicts, review threads still open), don't archive its session: report why and what it needs.

When the owner asks for the PRs that are ready, give a "Ready to merge" list: each PR you consider ready, one line on why, so the owner can reply `/ship <numbers>` or `/ship all`. Don't append it to other messages.
