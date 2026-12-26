# Streaming spike

The report of the streaming spike: what was built, the numbered decisions for the owner
to confirm, and what was found. The design is [STREAMING_PLAN.md](STREAMING_PLAN.md). The
branch starts from `packages-spike` at c022035.

## Decisions

Each records what was open, the options, the choice and why, and what depends on it. None is
the owner's yet.

**S1. What a query over a changing input means.** Options: a stream of results with its own
semantics; the value of the query over the input so far. Chosen: the second. The executor is
then the oracle for everything here, and a query means the same run once or kept current.
Depends on it: all of it.

**S2. How list elements are named.** Options: by position (as JSON Patch); by value with a count
(Z-sets: DBSP, Differential Dataflow); by an id. Chosen: an id decided by the node that mints
the alignment, with a separate place where the order is the result's own. Positions shift at every
insert; a Z-set forgets order, which NQL's lists have, and names a nested row by its whole
content. Depends on it: every rule, the wire format.

**S3. The shape of a change.** Options: flat relations, one per level (shredding); a tree. Chosen: a
tree, since the ids line up at each axis; the flat form is a layout of the same change, for columns.

**S4. What nodes keep.** Options: each keeps its inputs (DBSP's integrals); one copy of the source's
rows and lookups through the plan. Chosen: the second.

**S5. Another plan or another evaluator.** Options: a plan of deltas made by a rewrite; the same
LQP with a second evaluator. Chosen: the second, after rewrites that a single run gains from too.

**S6. Late rows are a fact of the source,** not of each window.

**S7. Changes are not first-class in queries.** To be tested against real queries.
