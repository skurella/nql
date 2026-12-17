# Review round 2: tests, docs, site of #135 (3776a73)

Opus reviewer, 2026-12-17. Substantive findings, fixed in 81f6db0:
1. 19 corpus queries in OPTIONAL_QUERIES resolved a list's missing element
   inside a projection and became annotation errors under their old
   comments; rewritten without the projection (`marks ?? 0`, `rows!.f`,
   `people.(has_value(age) and age! > 30)`, ...), and the errors gathered
   under a comment in OPTIONAL_STEP_QUERIES.
2. Misleading comments in OPTIONAL_STEP_QUERIES (lists of optional lists).
3. Capability loss to state: `group(marks.{m: it}, by: {m})` no longer
   works (structs over optional values are optional; group over optional
   elements unsupported). In the PR description; raised with the owner.
4. A fact repeated across lqp.md, scope.md, execution.md.
Nits fixed: operator-cardinality "value" -> "result"; projection.md links
the null rule; querydiff docstring; a test now asserts the body's error
value; a depth-1 node-invariant case.
