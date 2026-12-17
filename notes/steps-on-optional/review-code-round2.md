# Review round 2: planner and executor of #135 with projections skipping list elements

Fable reviewer, 2026-12-17, at 818e4a1. Nothing substantive. About 450
hand-written probes on the optional catalog and an extra catalog
(list(list(int)?)?, list(int?)?, list(struct?)?, ...), 280,000 random
queries for crashes (none), and 70,000 random queries against an oracle
(`S.(body)` against `S[has_value(it)]!.(body)` re-spread over the null
positions): all agreed.

Nits, fixed in 3776a73:
1. The `x!` span was `step.span.start .. suffix_span.start`, which includes
   whitespace before the dot; now the dot's own source span.
2. lqp.md said a null row "holds error values"; only what the value reads
   of the input is an error.
