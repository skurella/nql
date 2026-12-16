# Review round 1: planner and executor of the rebuilt #135 (e709389)

Fable reviewer, 2026-12-16. No correctness bugs. About 480 hand-written
probes plus 41,095 corpus and generated queries against main: no crash, no
ok -> error, no value change of a query that worked; 4,142 error -> ok, all
node values conform to their types.

Nits:
1. builder.py `_present`: the added `x!` takes the first span recorded for
   the source node, so with a shared field read
   (`people.{x: address.city, y: address.{city}, z: address.(city)}`) both
   `assert_present` nodes span the first `address`. Pass the dot's
   `node.source.span` instead.
2. Stale comments: lqp/__init__.py 436-437 (flatten "list at K is present"),
   538 (aggregate "not optional"), builder.py 236-237 ("of a kind filters
   support").

Observation: `group(people, by: {age: age.(it)})` is rejected ("not a pure
field reference") since the step on an optional `age` skips null; the same
spelling on a present field is accepted.
