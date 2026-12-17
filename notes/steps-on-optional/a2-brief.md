# Brief: `??`, `has_value` and `!` resolve a list's optional elements

For a child session (Opus), 2026-12-17. One PR off `origin/main`.

## The change

Today (`docs/language/resolving-optional-values.md`, "Types"):
`??`, `has_value` and `!` resolve the outermost `?` of their operand's
value in each row of the enclosing context `K`. On a list that is not
optional but has optional elements they are annotation errors; the docs say
"for `rows.mark : list(int?)`, write `rows.(mark ?? 0)`, not
`rows.mark ?? 0`".

The owner decided: they resolve the outermost `?` **from the outside in**.
If the value in the row is optional, they resolve it, as today. If it is a
list that is not optional, they resolve the first optional level inside it,
going inward: its elements', or for a list of lists the first optional
inner level. Exactly one level is resolved, so an optional list of optional
elements still resolves the list itself.

With `marks = [6, null, 8]` (`list(int?)`), `ys` a missing `list(int)?`,
`nested = [[1, 2], null, []]` (`list(list(int)?)`):

| Query | Today | After |
| --- | --- | --- |
| `marks ?? 0` | annotation error | `[6, 0, 8]` of type `list(int)` |
| `has_value(marks)` | annotation error | `[true, false, true]` of type `list(bool)` |
| `marks!` | annotation error | `list(int)`, with the `'!' found null` error value in the missing element (propagation per `docs/language/error-propagation.md`) |
| `has_value(ys)` | `false` | same: `ys` itself is optional |
| `has_value(nested)` | annotation error | `[true, false, true]`: the inner lists' `?` |
| `rows.f ?? 0` (optional catalog, `rows.f : list(int?)`) | annotation error | `[5, 0, -1]` |

On the elements, `??`'s fallback is one value per row of `K`, lifted to
each element, as an operator's operand is. Whether a fallback that is a
list aligned with the elements pairs element by element, and anything else
the docs don't settle, is a question for the owner, not a decision.

`??` on lists (a list fallback for a list value) stays unsupported.

## Why, and what comes after

PR #135 (steps on an optional value, being rebuilt by the session that
created you) will make a projection skip a list's missing elements, so
`marks.(it ?? 0)` stops working there; `marks ?? 0` is its replacement.
This PR must land first and must not depend on #135: on `main` steps on an
optional value are still unsupported. Where the docs today recommend
`rows.(mark ?? 0)`, recommend the new form instead.

Semi-structured data (separate design, `docs/directions/2026-11-28-semi-structured.md`
on PR #138) is out of scope: a dynamic value is one value, so these
operators keep resolving it whole.

## Rules

Follow `AGENTS.md` and `web/AGENTS.md`: Fable reviews of the plan and the
implementation until clean; the before/after comparison with
`python/tools/querydiff.py compare origin/main` and generated queries,
every difference accounted for in the PR description; docs changed
minimally (`resolving-optional-values.md`, and any page the change makes
false); the language reaches the site (tour, Language page, roadmap) as
`web/AGENTS.md` says; commits authored by the owner with no attribution
lines; a fresh branch named after the change. You may rebase your own
branch and push it with `--force-with-lease`. Put plans and questions to
the owner in your own session chat. Tell the orchestrator
(`session_01K7W2Lb4dxNj6Dk6CLWwXmD`) when your PR merges, and send the
session that created you (`session_01K7W2LYRi96B6ibEn8CZNc8`) a one-line
note then too, since #135 rebases on it.
