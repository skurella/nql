---
description: Merge PRs the orchestrator listed as ready, hand over and archive their sessions
argument-hint: <PR numbers, or "all">
---

The owner approves merging these PRs: $ARGUMENTS ("all" means every PR in your latest "Ready to merge" list).

For each PR:

1. Send the child session that owns it, with `send_message`: the owner approves the merge. When it is ready (CI green, description final, rebased on the latest `main`), squash-merge it with the PR title plus ` (#N)` as the commit title and the description verbatim as the body. Then send you, in one message, the merge commit SHA and the handover from AGENTS.md ("A finishing child hands over"): leftover work with enough context to brief a new session, learnings that should change the rules, and whether it is still handling other work (another PR, an open discussion). No further pushes to this PR.
2. When the report arrives: relay the merge to the children it affects, per AGENTS.md; add rule-worthy learnings to the open rules PR (opening one if none is open) and list them for the owner; list the leftover work for the owner with a suggested next step for each; then archive the child session, unless it said it is still handling other work.

If a PR can't be merged (CI red, conflicts, review threads still open), don't archive its session: report why and what it needs.

Whenever you report status to the owner, end with a "Ready to merge" list: each PR you consider ready, one line on why, so the owner can reply `/ship <numbers>` or `/ship all`.
