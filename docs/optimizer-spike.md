# Optimizer spike: a logical optimizer for the LQP

A spike, not a design: it answers questions with measured results, and its
code (branch `optimizer-prototypes`) is not meant to merge. The question is
how an optimizer for the LQP should be built, not which rewrites it should
do: how plans are matched, how rewrites are expressed and applied, how rules
are selected and ordered, how termination and confluence are handled, and how
correctness is checked. The optimizer is *logical*: no statistics, no row
counts, no cost model based on data sizes.

Six engines were built over one shared substrate and one rule set. They were
run on the query corpus and on 2000 generated queries, each plan executed on
five catalogs. The [Decisions](#decisions) the spike made on its own are
listed at the end, numbered, for the owner to confirm;
[Open questions](#open-questions) are separate.

Terms used beyond `docs/cardinality.md`'s:

- The *depth* of a cardinality is its length; a node's depth is its type's.
  (`zip_depth` keeps its own meaning: the number of zipped axes.)
- A value's *shape* is its list lengths at every axis: what a lift reads from
  its donor.
- To *restrict* a value at an axis is to keep, at that axis, only the
  elements a bool predicate selects: what a filter does at the last axis,
  and `OuterFilterNode` (below) at an outer one.
- Of a lift's output axes, the first `zip_depth` are its *zipped axes* and
  the rest of the donor's are its *broadcast axes*; the producer's own axes
  past `zip_depth` follow them.
- A *table projection* is a `ProjectionNode` with non-empty cardinality (it
  has an input).
- An engine *fails an invariant* when a node it builds fails its
  `__post_init__` check; nothing is executed. That is what "unsafe" means
  below: no unsafe engine returned a wrong value.

## Summary

- **Types should be derived, not stated.** Every LQP node's `output_type` is a
  function of its kind, its parameters, its children's types and the
  alignments a filter or group mints. Smart constructors that compute it
  reproduce the annotator's type for all 423 corpus queries. With them a
  rewrite never writes a type, and the node invariants check every rewrite on
  construction.
- **Minted alignments behave like bound variables.** If a filter mints its
  alignment from its predicate and the cardinality of its input up to the
  filtered axis, common-subexpression elimination (CSE) is plain hash-consing,
  and pushing a filter through a projection keeps every alignment unchanged.
  The price is that a rewrite anywhere inside a predicate changes the filter's
  alignment, and with it the type of every node above.
- **Rewrites must apply to DAG nodes consistently, or the invariants fail.**
  Nodes that read one filter are tied together by its alignment. Only drivers
  that normalize a node before any parent is built are free of invariant
  failures here: normalizing constructors and Stratego's `innermost`. So are
  the e-graph and the Cascades memo, which reconcile alignments by unification.
  Sweeps, a worklist driver and path-based strategies fail an invariant
  on 1–30% of generated queries. That even normalizing constructors needed a
  rule fix (a rule removing an alignment has to match every node that mints
  it) shows how sharp this is.
- **Inconsistent plans fail invariants; wrong values need differential
  testing.** Every inconsistent intermediate plan failed an invariant during
  construction. Three bugs got past the invariants and were found otherwise:
  `-0.0` merged with `0.0` by hash-consing (found by reading the code), an
  unsound case in filter-through-group (found by hand-written queries), and
  lost or renamed alignments in output types (found by the harness). After the
  fixes, no engine returns a wrong value on the 2423 test queries and 19
  regression queries; that is the claim, not more. Generated queries run on
  reshaped catalogs found most bugs; the corpus alone found one class.
- **Measured effect** (normalizing constructors): corpus −15% nodes, −26% work
  (values the executor computes); generated −16% / −22%. Hash-consing alone
  gives −2% / −1% on the corpus. Field shortcuts and lift rewrites carry most
  of it. Filter pushdown adds 4 points of work on generated queries and
  nothing on the corpus; dead-field elimination and filter-through-group add
  2–3 points each on generated queries.
- **Recommendation:** start with smart constructors, hash-consing with
  structurally minted alignments, and rules applied in the constructors,
  written as Python `match` functions, plus a separate top-down pass for
  demand. Keep the e-graph in reserve until a rewrite has to be chosen by cost.
  Here it cost about 4× as much per query; it found slightly smaller plans
  but saved less work than oriented rules.

## Setup

### Shared substrate (`nql/optimizer/core.py`)

- **Generic view.** `children(node)`, `params(node)` and `kind(node)` let an
  engine match and rebuild nodes without a case per kind.
- **Smart constructors with type inference (`Interner`).** `mk.lift(p, d, z)`,
  `mk.field_access(x, f)`, `mk.filter(x, pred)` and the rest compute
  `output_type` from their arguments; `mk.rebuild(node, new_children)`
  computes it again. A `GroupByNode`'s type is inferable too: `value` keeps
  the input fields whose names the key does not use. Importing a builder plan
  through the constructors reproduces every corpus type up to renaming of
  alignments.
- **Hash-consing.** With sharing on, a node structurally equal to an existing
  one *is* that node. Literals are compared by type and `repr`, so `-0.0` and
  `0.0` stay apart. Filters and groups mint their alignments from their
  structural key ([Decision 3](#decisions)), so two equal filters are one node
  with one alignment.
- **`OuterFilterNode(input, predicate)`**, an optimizer-only node: a
  restriction at an *outer* axis of a deeper value, where the predicate is at
  a prefix of the input's cardinality. A `FilterNode` is the case where the
  predicate is at the input's whole cardinality. The spike's `OptExecutor`
  executes it. It is what makes filter pushdown local (below).

### The rule set

The same rules, written once as Python functions (`rules_py.py`, 13 functions)
and once in the pattern language (`rules_dsl.py`, 28 rules: the Python
`restrict_down` covers 9 cases and `simplify_donor` 5):

| Family | Rules | What it does |
| --- | --- | --- |
| shortcut | `field_of_projection` | `FieldAccess(Projection{…, f: x, …}, f) → x`. |
| fold | `fold_binary`, `fold_unary` | Evaluate operators on literals; skip a fold that raises (`1 / 0`). |
| lift | `field_into_lift`, `binary_out_of_lift`, `unary_out_of_lift`, `aggregate_out_of_lift`, `lift_of_lift`, donor and projection-input simplification, `identity_projection` | Compute before broadcasting: `Binary(Lift(a, d), Lift(b, d)) → Lift(Binary(a, b), d)`, `count(Lift(students, courses)) → Lift(count(students), courses)`. Read a field before broadcasting. Fuse a lift of a lift. A lift reads only its donor's shape and a table projection only its input's, so either can be replaced by a smaller node of the same shape. |
| restrict | 9 `restrict_*` cases, `filter_true` | Push a restriction towards the leaves; drop `[true]`. |

The shortcut is the static field-access shortcut `docs/lqp.md` defers. That
section says the table-column case "generally cannot be shortcut at build time
because the column values aren't materialized until execution". This spike
disagrees: in the LQP the column *is* the field's node, so
`FieldAccess(Projection{a: x} from in, "a") → x` needs no values, whatever the
projection's cardinality. `_project` assembles rows from the columns and
`_field_access` takes the column back out, unchanged.

Filter pushdown needs no rewriting of the predicate. In the single-tier LQP
the predicate is just a bool value at the filtered cardinality, wherever it
was computed from. Filtering a projection is restricting each of its fields
and its input by that same predicate:

```text
Filter(Projection{f1: x1, f2: x2} from in, pred)
  → Projection{f1: OuterFilter(x1, pred), f2: OuterFilter(x2, pred)} from Filter(in, pred)
```

Each `OuterFilter` then moves down on its own: through a binary operator
(restrict both operands), a field access (restrict the producer), a lift (the
producer at a zipped axis, the donor at a broadcast one), an aggregate (the
operand, at an axis outside the fold). At a node at the predicate's
cardinality it is a plain `FilterNode`, which the same rules keep pushing; it
stops where no case applies: at a scan, at an axis of a lift's producer past
the donor's, or at a filter or group of the same axis. A global operation,
*restrict this subgraph to these rows*, has become a node that local rules
push through. Because the restriction is a node, it also works in the
e-graph, where a recursive rewrite of a subgraph would have to pick one of
many alternatives.

Which axis a rule applies to is decided from cardinalities, not node identity.
With hash-consing, `courses.{nested: courses}` reads one `Scan(courses)` node
twice: as the row (zipped) and as the whole table (broadcast). Restricting the
row must restrict the donor of `Lift(Scan(courses), Scan(courses), 0)`, not
its producer. Substituting the filtered node for `courses` wherever it appears
would filter both.

### Harness (`spike/`)

- `harness.py` plans a query, optimizes it, and executes both plans on five
  catalogs: the test catalog and four copies with the same types and reshaped
  data (`catalogs.py`: tables of 0–7 rows, nested lists of differing lengths,
  some ints replaced by 0). The test catalog alone has 3 rows in every top-level
  table and equal-length nested lists, which would hide a rewrite that read the
  wrong donor.
  - Results are compared exactly (`strict_equal`: `1`, `1.0` and `true`
    differ, `-0.0` and `0.0` differ, lists and struct fields in order).
  - Errors are compared by kind and message.
  - The output types are compared up to a substitution of alignments that
    maps every catalog alignment to itself ([Decision 4](#decisions)).
- `gen.py` generates queries over the test catalog. It is scope-directed: it
  tracks the input frames and the fields in them, so names usually resolve,
  and filter predicates usually compare a field of the element. It keeps
  queries that annotate and have at least 8 LQP nodes. Most queries that fail
  at execution are dropped; 20% are kept, to test that the optimizer adds no
  error. `generated.txt` is 2000 queries, seed 0:
  - 86% of filter predicates read data;
  - 172 queries contain a lift with `zip_depth > 0`;
  - 15 fail on the test catalog;
  - 533 return an empty list.

  Earlier versions are not in the repo. In development runs, a grammar-only
  version accepted about 0.1% of attempts and found nothing. A second version
  found most bugs, but about 70% of its filters had constant predicates
  (`[true]`), which inflated both the filter-pushdown gain and the crash rates
  of the unsafe drivers. All numbers below use the third version.
- Metrics: LQP node count (each shared node once), and *work*: every list
  element and scalar of every node's result, each node evaluated once, on the
  test catalog, not counting `ScanNode`s (catalog lookups). Work is a
  measurement on one dataset, not a cost model.
- `regressions.txt` holds every query that exposed a bug in this spike;
  `run_regressions.py` runs every engine on it.
- `verify_rules.py` checks each rule firing on its own, for both rule sets and
  on all five catalogs: the matched node and its replacement evaluate the
  same, or the replacement fails only where the original does.

## The engines

**A1, bottom-up sweeps** (`passes.py`). Rebuild the DAG from the leaves once per
round; at each node, apply rules until none fires; repeat until the root is
unchanged.

**A2, normalizing constructors** (`passes.py`). The rules run inside the smart
constructors: building a node returns its normal form. The node's children were
normalized when they were built, and a rule's replacement is built through the
same constructors, so it is normal too. Optimizing a plan is importing it. This
is what peephole folders in IR builders do.

**A3, worklist with replace-all-uses** (`passes.py`), shaped like MLIR's greedy
driver. Pop a node; if a rule rewrites it, rebuild every node above it (the
nodes are immutable, so this stands in for in-place replace-all-uses), and push
the new nodes.

**B, pattern language and strategies** (`pattern.py`, `rules_dsl.py`,
`strategy.py`). A rule is a pattern, a guard and a template:

```python
Rule(
    "binary_out_of_lift",
    P.BinaryExpr(P.Lift(a, d, zip=z), P.Lift(b, d2, zip=z), op=o),
    T.Lift(T.BinaryExpr(a, b, op=o), d, zip=z),
    guard=lambda m: m.card("a") == m.card("b")
    and m.card("d") == m.card("d2")
    and m.o in TOTAL_BINARY,
)
```

Rules do not know their engine. Matching reads terms through an `Access` (one
alternative for a DAG node, one per e-node for an e-class), and templates build
through a constructor API that both the interner and the e-graph implement.
Strategies are Stratego's combinators (`Seq`, `Choice`, `Try`, `Repeat`, `All`,
`One`, `bottom_up`, `top_down`, `innermost`, `outermost`), memoized per
(strategy, node), so a shared node is rewritten once.

**C, e-graph with equality saturation** (`egraph.py`), egg-style:

- E-classes in a union-find, a hashcons, congruence closure on rebuild, and the
  `rules_dsl` rules e-matched.
- The class analysis is the type. A merge asserts two values are equal, so it
  *unifies their types*: a second union-find over alignments.
  `Filter(x, true) = x` identifies the filter's alignment with x's. An
  alignment from outside the e-graph (the catalog's) is kept as the
  representative, so merges never rename a catalog alignment.
- A minted alignment is a function of its key, so when merges make two keys
  equal, what they minted is unified as well: congruence closure for
  alignments.
- Extraction picks one e-node per class by cost and builds LQP nodes with the
  class's canonical type. An e-node is not extractable when its node would break
  an invariant under that type, such as a filter whose minted alignment has been
  identified with its input's.
- Two costs: tree size, and *depth-weighted*, where a node at depth n costs 4ⁿ
  (every axis assumed to hold 4 elements per list).

**D, Cascades-style memo** (`cascades.py`), on the e-graph's data structure.
Exploration is top-down and on demand (a child group is explored only when a
rule's pattern looks into it), each rule is applied at most once per group
expression, and there is no congruence closure after merges.

## Results

Every distinct query in `python/tests/queries.py` (423), and the 2000
generated queries, optimized and executed on five catalogs:

- *Same* also counts a query whose original plan fails and whose optimized plan
  succeeds ([Decision 5](#decisions)); there were 7 such generated queries for
  A2.
- *Crash* means the optimizer failed a node invariant.
- *Wrong* counts different values, types, errors or added errors.
- Node and work changes are over the queries that did not crash.
- Times are the optimizer's own, in CPython on this container. They varied by
  up to 2× between runs; they show orders of magnitude only.

### Corpus (423 queries)

| engine | same | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 423 | 0 | 0 | −2.0% | −0.7% | 0.06 |
| A1 bottom-up sweeps | 423 | 0 | 0 | −15.1% | −26.4% | 0.13 |
| A2 normalizing constructors | 423 | 0 | 0 | −15.1% | −26.4% | 0.13 |
| A3 worklist + rebuild above | 423 | 0 | 0 | −15.0% | −26.4% | 0.13 |
| B innermost | 423 | 0 | 0 | −15.1% | −26.4% | 0.35 |
| B fixpoint(bottom_up) | 423 | 0 | 0 | −15.1% | −26.4% | 0.36 |
| B outermost | 407 | 16 | 0 | −15.2% | −25.3% | 0.32 |
| C e-graph, tree size | 423 | 0 | 0 | −15.5% | −8.8% | 0.46 |
| C e-graph, depth-weighted | 423 | 0 | 0 | −15.4% | −26.1% | 0.51 |
| D Cascades, depth-weighted | 423 | 0 | 0 | −15.3% | −26.1% | 0.40 |

### Generated (2000 queries)

| engine | same | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 2000 | 0 | 0 | −4.3% | −1.4% | 0.41 |
| A1 bottom-up sweeps | 1934 | 66 | 0 | −15.3% | −21.3% | 0.88 |
| A2 normalizing constructors | 2000 | 0 | 0 | −16.1% | −21.8% | 0.81 |
| A3 worklist + rebuild above | 1982 | 18 | 0 | −15.9% | −21.5% | 0.90 |
| B innermost | 2000 | 0 | 0 | −16.1% | −21.8% | 1.25 |
| B fixpoint(bottom_up) | 1931 | 69 | 0 | −15.3% | −21.2% | 1.23 |
| B outermost | 1397 | 603 | 0 | −14.8% | −18.9% | 1.19 |
| C e-graph, tree size | 2000 | 0 | 0 | −17.2% | −16.5% | 2.93 |
| C e-graph, depth-weighted | 2000 | 0 | 0 | −16.5% | −19.9% | 3.27 |
| D Cascades, depth-weighted | 2000 | 0 | 0 | −16.5% | −19.8% | 5.87 |

Without `filter_true`, the one rule that removes a minted alignment, A1 crashes
on 1 generated query and A3 on none.

### Which rules matter (A2)

Each row includes hash-consing.

| rules | corpus nodes | corpus work | generated nodes | generated work |
| --- | ---: | ---: | ---: | ---: |
| all | −15.1% | −26.4% | −16.1% | −21.8% |
| without shortcut | −10.1% | −20.4% | −6.7% | −9.5% |
| only shortcut | −7.4% | −5.5% | −8.1% | −7.2% |
| without fold | −9.8% | −25.8% | −11.9% | −20.8% |
| only fold | −6.7% | −1.2% | −5.7% | −1.5% |
| without lift | −12.4% | −6.0% | −6.6% | −6.3% |
| only lift | −5.8% | −19.9% | −6.2% | −9.9% |
| without restrict | −15.2% | −26.3% | −14.2% | −17.8% |
| only restrict | −1.6% | −0.6% | +0.5% | +1.3% |

The families depend on each other: restrict alone makes generated plans
*bigger* (a pushed filter becomes one restriction per field until the
shortcut removes the projection); with the others it gains 2 points of nodes
and 4 of work. Most frequent firings on generated queries: `restrict_down`
1813, `field_of_projection` 1106, `simplify_donor` 1088, `binary_out_of_lift`
736, `fold_binary` 690, `field_into_lift` 678. Saturation stayed small (at most
144 e-nodes for any generated query), and every query saturated.

## Findings

### 1. Types are a derived analysis; let constructors compute them

Every node's type follows from its children and parameters, plus minted
alignments. The builder computes these types from the annotator. An optimizer
needs the same computation from the node's own inputs, because a rewrite
produces nodes the annotator never saw. With inference in the constructors, a
rule says what to build, never what type it has. The `__post_init__`
invariants then check every rewrite as it happens, and a type that changes
below a node (a filter now mints a different alignment) reaches every node
above it when they are rebuilt.

### 2. Minted alignments are bound variables

A filter or group mints a fresh alignment, and every node computed from its
rows carries that alignment in its cardinality: the filter binds it, nodes
above refer to it. Two consequences:

- **Equality is up to renaming.** Two builder filters with the same input and
  predicate are equal values with different alignments, so CSE has to rename
  one alignment to the other in every node above. If instead the alignment is a
  function of the filter's structure ([Decision 3](#decisions)), equal filters
  mint the same alignment, and CSE is plain hash-consing.
- **Some rewrites change a bound alignment.** `Filter(x, true) → x` replaces
  the filter's alignment with x's. With structural minting so does *any*
  rewrite inside a predicate, because the predicate is part of the key. Every
  node above then has a new type.

The keys were chosen so that the restrict rules keep alignments unchanged.
Every value restricted by one predicate at one axis gets one alignment, so the
projection's fields and input in the pushdown above agree without further work.

Structural minting has a cost the other way too. Alignments are decided by
syntax, so a rewrite that reaches the same lists by another route can lose an
alignment equality the original had. Filter-through-group (finding 13) builds
a new group whose nested `value` alignment is fresh, where the original filter
on group rows kept the group's. Values are equal; one generated query's output
type was not, and the harness caught it.

### 3. Rewrites apply to DAG nodes, consistently, or invariants fail

In a tree, rewriting one occurrence of a subterm is legitimate. In the LQP,
occurrences of a node are tied together by the alignments in their types.
`courses[p].{title}` reads the filter twice, through `FieldAccess(filter,
"title")` and as the projection's input. A strategy that rewrites inside `p`
along one path (Stratego's `one`, and `outermost`, which is built from it)
rebuilds the field access with the filter's new alignment and leaves the
projection's input with the old one. The projection's invariant fails: B
outermost's 16 corpus crashes, with rules that each keep the type of the node
they rewrite.

Drivers that rewrite whole nodes (A1, A3, `fixpoint(bottom_up)`) rebuild every
occurrence of the node they rewrite, but they also build new nodes from nodes
not yet visited in the current sweep. `filter_true` caused nearly all their
crashes. One sweep rewrites `Filter(staff, true) → staff` at one node, while an
earlier rule in the same sweep had already built
`FieldAccess(Filter(staff, true), "name")` from the old form. A `Projection{name:
…} from staff` then mixes the two alignments. Forwarding rewritten nodes to
their replacement does not fix it (A1 with forwarding still crashes);
rebuilding everything above the rewritten node does not either (A3). The
sibling `Filter(FieldAccess(staff, "name"), true)` is not above it, but uses
the same alignment. Without `filter_true`, a sweep still crashed once: a rule
built a node from a filter whose predicate the same sweep rewrote later, which
re-minted the filter's alignment.

Free of these failures:

- Normalizing constructors (A2) and `innermost` (B), which are the same
  discipline. A node is in normal form before any parent is built, and its
  normal form depends only on its structure, so every node that shares an
  alignment is normalized the same way.
- The e-graph and Cascades, which never destroy a form and reconcile alignments
  by unification.

The A2 argument needs one condition on the rules, found by the reshaped
catalogs' generated queries. A rule that removes a minted alignment has to
match *every* node kind that mints it. `filter_true` first matched only
`FilterNode`; on `students.{f1: courses.{lectures}[true]}` it removed the
filter of the projection's input, but not the `OuterFilterNode` of the nested
`lectures` field, which shares its alignment, and the projection failed its
invariant.

None of these failures produced a wrong value: each was an invariant failing
during optimization. The cause is structural minting
([Decision 3](#decisions)) together with rules that change a minted alignment,
not single-tier as such; with builder-assigned alignments, a predicate rewrite
would keep the filter's alignment, and only `filter_true` and CSE would change
alignments.

### 4. Invariants catch inconsistency; differential testing catches the rest

After the fixes below, no optimized plan returns a wrong value or an added
error on the 2423 test queries and the 19 regression queries
(`spike/regressions.txt`, every query that exposed a bug here). Every
inconsistent intermediate plan failed a node's `__post_init__` check (or
`relative_field_type`'s prefix check) while it was being built: a cardinality
that should have started with another did not. Three kinds of bug got past
the invariants:

- *Lost or renamed alignments in output types*: the e-graph making a minted
  alignment the representative of a catalog one; filter-through-group losing an
  alignment equality. The harness's type comparison caught them once it
  required catalog alignments to map to themselves; the first version
  accepted any substitution and missed them.
- *`-0.0` merged with `0.0`* by hash-consing, in every engine. Neither the
  invariants nor the first harness (which compared floats with `==`) could see
  it; a review found it by reading the code.
- *An unsound rule case*: filter-through-group translated an aggregate that
  folds the group axis, re-aggregating over elements instead of groups
  (finding 13). The generator never binds a group and aggregates over it, so
  no generated query exercised it; a review found it with two hand-written
  queries.

The corpus found only the `outermost` problem; generated queries found the
rest. Executing on reshaped catalogs mattered. Per-firing verification
(`verify_rules.py`: 16266 firings, both rule sets, five catalogs, none
failing) names the guilty rule. A planted bug, dropping the totality guard of
`aggregate_out_of_lift`, was caught at 37 firings, including on the corpus
query `students[cohort = max(students.cohort)]` with `students` empty. On the
test catalog alone it was caught once.

### 5. Partial operators limit where computation may move

`/` and `%` raise on zero, and `min`, `max` and `avg` on an empty list.
Hoisting `Binary(Lift(a, d), Lift(b, d))` to `Lift(Binary(a, b), d)` evaluates
the operator on `a` and `b` even where the donor has no rows:
`courses[false].(1 / 0)` succeeds and returns `[]`, its hoisted form raises.
So would hoisting `avg(Lift(students[false].cohort, d))`. The lift rules are
therefore limited to total operators (`TOTAL_BINARY`, `TOTAL_AGGREGATES`);
`unary_out_of_lift` has no guard only because both unary operators are total.
Folding skips any `ArithmeticError`.

The other direction is allowed ([Decision 5](#decisions)) and happens more
than pushdown alone. `field_of_projection`, donor simplification and
projection-input simplification delete evaluation outright:
`courses.{title, x: 1 / 0}.title` fails as built and succeeds optimized. An
optimizer needs totality as a property of each operator, in `ops.py`, read the
same way everywhere.

### 6. Shape-only edges and the equal-cardinality assumption

A lift reads only its donor's shape, and a table projection only its input's.
Every guard that asks "same shape?" is answered from types, on the assumption
that **two nodes with equal cardinalities have equal shapes**. Donor
simplification (`Lift(p, Projection(…) from in) → Lift(p, in)`) relies on it,
as do `binary_out_of_lift` (two donors of equal cardinality are
interchangeable), `lift_of_lift`, `identity_projection`, `field_of_projection`
(a column has its projection input's lengths), structural minting, and all
restrict rules.

For today's nodes no counterexample turned up on the five catalogs. That is
weak evidence: every list in the test catalog has its own alignment, and the
reshaped catalogs keep the types. And the assumption is **not something
`docs/cardinality.md` promises**: alignments "are never compared to decide
which rows two values pair by". The planned slice `[0]` would break it:
`courses[0].lectures` and `courses[2].lectures` would both be at `(L,)` with
different lengths. A
wrong-length shape source would not always fail loudly either: `_project`
indexes columns without a strict zip, so `identity_projection` could truncate
silently. Either the assumption becomes a stated LQP invariant (and slices mint
an alignment), or these rules need a different shape test
([Question 4](#open-questions)).

### 7. Without statistics, rule orientation is the cost model

The rewriting engines (A, B) bake in heuristics: compute before broadcasting,
read fields early, filter early. The e-graph has to state them as a cost. Tree
size cannot see the main gain: `Lift(count(students), courses)` has as many
nodes as `count(Lift(students, courses))` but does |courses| times less work.
So tree-size extraction loses most of the work saving (−8.8% vs −26.4% on the
corpus). The depth-weighted cost (4ⁿ per node at depth n) recovers most of it.
That cost assumes every axis has a constant fan-out; filter pushdown would need
a second assumption (a filtered axis is smaller) to be chosen at all. With tree
size, the e-graph actually undoes a pushdown (finding 11).

For the rewrites tried here, oriented rules lost nothing to the e-graph on
work. The e-graph found slightly smaller plans: tree size −17.2% nodes and
depth-weighted −16.5%, against A2's −16.1% on generated queries. Both saved
less work (−16.5% and −19.9% against −21.8%). Tree costs count a shared class once per use, and exact
DAG-aware extraction is NP-hard; neither was a problem at these sizes.

### 8. E-graphs: what NQL adds

Four things beyond egg's standard design:

- alignment unification as part of the class analysis;
- congruence closure over minted alignments (the mint table is re-canonicalized
  after merges; without it, a generated query of an earlier, unsaved set
  crashed);
- a rule for which alignment represents a unified set (the catalog's, or
  output types rename catalog alignments);
- extraction that knows the invariants (a filter whose minted alignment has
  been identified with its input's cannot become a `FilterNode`). The class then
  also contains the filter's input, since the identification came from a merge
  with it (`Filter(x, true) = x`). The code asserts rather than proves that
  every class keeps an extractable member.

All rules here are oriented, so saturation always terminated, and quickly. A
commutative or associative rule would change that.

### 9. Cascades vs saturation

On the same rules and data structure, the Cascades memo gave the same plans as
the e-graph to within 13 nodes over 2000 queries. Counted the same way (one
attempt per rule whose root kind matches an expression), it made 265k rule
attempts against saturation's 411k. Without congruence closure it ended with
twice as many e-nodes (89k vs 46k: congruent duplicates are never merged), and
it was slower: 5.9 against 3.3 ms per generated query in the table, 1.6–1.8×
across runs. The saturation here is
naive, re-matching every class every iteration rather than incrementally as
egg does, so both numbers overstate its cost. Cascades' per-expression
bookkeeping makes termination trivial. Its on-demand exploration misses a rule
that would match only after a child group gains an expression that was not
explored first.

### 10. Rule-writing ergonomics and debuggability

- Hand-written `match` functions: 207 lines for 13 rule functions.
  `restrict_down` covers 9 cases and `simplify_donor` 5. Python's `match` with
  class patterns is already a pattern language, and guards and replacements are
  ordinary code.
- Pattern language: 28 rules in about 200 lines, plus 270 lines of matcher and
  templates. 8 of the 28 need a Python function as replacement, because a
  projection has a variable number of fields or a literal has to be evaluated.
  The gain is that one rule runs in every engine and can be listed, counted and
  traced by name with its bindings (`spike/explain.py`).
  `explain_failure(pattern, node)` says where a pattern stopped matching.
- The e-graph is the hardest to explain. Why an extracted plan looks the way it
  does needs a proof of equivalence (egg's explanations), which was not built.
  Cascades is easier: each merge comes from one rule applied to one expression.

### 11. The rule set is confluent in practice; engines differ only by cost

- Normalizing constructors with the rule list in 9 orders (the given order and
  8 random permutations) reached one normal form for every one of the 2423
  queries (`spike/confluence.py`; plans compared as text with alignments named
  in order of appearance). Rule order is not a tuning knob for this rule set. A
  critical-pair check would turn the observation into a proof.
- `innermost` over the pattern-language rules produced exactly A2's plan on all
  2423 queries. Two independently written rule sets, one in Python `match`, one
  in the pattern language, agree, so comparing engines is a cheap check of a
  rule translation.
- The e-graph's plan differs from A2's on 15% (depth-weighted) to 32% (tree
  size) of queries, smaller in some, larger in others: choices by cost. With
  tree size, the e-graph undoes a pushdown. `students.{n: name, c:
  cohort}[c >= 2024]` keeps the filter above the projection (8 nodes) rather
  than below it (9 nodes): a cost that counts nodes says filters should not move
  towards the leaves.

### 12. Demand needs its own pass

Normalizing constructors rewrite a node when it is built, before any of its
consumers exist, so they cannot drop what no consumer reads. Dead-field
elimination needs the opposite direction: a top-down pass that collects the
consumers' demand on every node and rebuilds projections without the fields
nobody demands (`demand.py`). A demand is the whole value, or a demand per
field; the empty demand asks only for the shape, which is what a lift's donor,
a table projection's input and `count` read. So `group(…).{n: count(value)}`
demands no field of the grouped elements, and the group input's projection
loses its non-key fields. Nodes no longer demanded must not be rebuilt at all:
they can read a field the pass just dropped (a crash the generated queries
found).

Normalize, prune, normalize: generated −17.6% nodes, −24.4% work (vs −16.1% /
−21.8% without the pass), about 330 fields dropped in about 160 queries; the
corpus barely changes (2 fields). An optimizer is therefore at least two passes
in opposite directions: bottom-up normalization and top-down demand, repeated
if either enables the other.

### 13. Some rewrites need a sub-derivation

A *sub-derivation* here is a rewrite whose replacement needs a second, recursive
rewrite of part of the plan, done inside the rule.

Filter through group: `Filter(GroupBy(x, key), pred)`, where `pred` reads the
group rows only through key fields, equals `GroupBy(Filter(x, pred_x),
Filter(key, pred_x))`. `pred_x` is `pred` translated to one value per element
of x: `FieldAccess(group, k)` becomes `FieldAccess(key, k)`, and a lift onto the
groups becomes a lift onto the elements. A group is kept or dropped whole, so
the remaining groups keep their order of first occurrence. The translation is a
recursive function inside the rule, which fails on any other read of the group
(`value`, the whole row) and on an aggregate that folds the group axis.

The first version missed that last case: it translated
`{g: group(results, by: {grade})}.{r: g[grade * 4 > sum(g.grade)]}`, where
`sum` folds over the groups, into a sum over the elements, which differs
whenever a group has more than one element. A review found it by hand; the
generated queries never exercise it, because the generator never binds a group
and aggregates over it. Fixed, it fired 226 times on generated queries (work
−24.2% with it vs −21.8%) and once in the corpus (`group(courses, by:
{lectures})[count(lectures) > 2]`). All values were the same, and one type lost
an alignment equality (finding 2). It is the rule with the least evidence
behind it.
Unlike the restrict rules, it cannot be split into local rules without a second
node, "this value, per element of the group's input", with push rules of its
own. The pattern language has no place for such a rule except a Python
replacement function, and in the e-graph it would have to translate one of many
alternative predicates.

## Comparison

| | A2 normalizing constructors | A1/A3 sweeps, worklist | B strategies | C e-graph | D Cascades |
| --- | --- | --- | --- | --- | --- |
| Invariant failures | none (with the rule condition of finding 3) | 1–3% of generated queries; rare without `filter_true` | `innermost` none; `outermost` 30% | none | none |
| Copes with the DAG | by construction (hash-consing) | per-node memo | memo per (strategy, node) | natively | natively |
| Cardinality invariants | checked at each construction | checked; transient states fail them | as A2 for `innermost` | need canonical types and invariant-aware extraction | as C |
| Rule ordering / termination | rule list order (irrelevant here: confluent); oriented rules terminate | same, plus sweep order | explicit in the strategy | none needed; saturation or a limit | once per expression |
| Explaining a result | trace of firings | trace | trace with bindings | needs proof explanations | merge log |
| Cost per query (generated) | ~0.8 ms | ~0.9 ms | 1.2 ms (`innermost`) | 3–3.5 ms | ~6 ms |
| Chooses by cost | no | no | no | yes | yes |
| Demand-driven rewrites | need a separate pass | same | a top-down strategy can carry demand | same as A2 | same as A2 |

## Recommendations for the eventual design

1. **Smart constructors that infer types**, used by the builder as well as by
   rewrites. They replace the builder's copying of types from the annotator
   with checks against it: the builder's existing assertion that the LQP type
   equals the annotated type becomes the test.
2. **Hash-consing with structurally minted alignments**, so CSE is free and
   equal filters are one node. This decides how alignments are minted for the
   whole LQP ([Decision 3](#decisions), [Question 1](#open-questions)), including
   the cost in finding 2.
3. **Rules applied in the constructors** (normalize on construction), written
   as plain Python `match` functions, with the rule condition of finding 3. A
   pattern language becomes worth its matcher once rules have to run in a
   second engine.
4. **A separate top-down demand pass** for dead fields.
5. **Land rewrites in order of value and risk:** field shortcut; donor and
   projection-input simplification; constant folding; lift rules with totality
   guards; then filter pushdown, which needs the outer-axis filter
   ([Question 2](#open-questions)) and the equal-cardinality assumption settled
   ([Question 4](#open-questions)).
6. **Make differential testing a standing test** of the optimizer: generated
   queries, executed on several reshaped catalogs, compared exactly (types with
   catalog alignments fixed), plus per-firing verification. The corpus alone
   would have missed nearly everything this spike found.
7. **Defer the e-graph** until a rewrite has to be chosen by cost (pushing a
   filter or not, the order of relationship traversals). By then it will need
   the additions of finding 8, and a cost model that can say a filtered axis is
   smaller.

## Decisions

Decisions the spike made without the owner, numbered for confirmation. Each
says what was undecided, the options, the choice and why, and which results
depend on it.

1. **One prototype branch.** *Undecided:* one branch per approach, or one for
   all. *Options:* per-approach branches; one branch. *Chosen:* one branch,
   `optimizer-prototypes`, with every engine side by side. One harness, one rule
   set and one query set make the comparison like for like, and stacking the
   shared substrate across branches would have cost rebases. *Depends:* nothing
   measured; branch layout only.
2. **Types are inferred by constructors, not stated by rules.** *Options:*
   rules state output types; rules keep the matched node's type; constructors
   infer types. *Chosen:* infer. Rules that change cardinalities (restrict,
   `filter_true`) would otherwise compute types by hand, and inference is
   checked against the annotator on every corpus query. *Depends:* every engine
   and all results.
3. **Minted alignments are a function of the minting node's structure.** A
   filter or outer filter mints by (predicate node, the input's cardinality up
   to and including the filtered axis). That cardinality always equals the
   predicate's (a node invariant), so in effect a filter's alignment is a
   function of its predicate alone, shared by every input it restricts. A group
   mints by (input node, key node). *Undecided:* how a rewrite's new filters and
   groups get alignments. *Options:* keep the builder's fresh alignment per node
   and rename on CSE; mint by (input, predicate); mint by predicate. *Chosen:*
   by predicate, because CSE is then hash-consing and the restrict rules keep
   alignments without renaming: every field restricted by one predicate shares
   the alignment of the restricted input. Minting by (input, predicate) would
   give each restricted field its own alignment. *Depends:* CSE results; the
   invariant failures of finding 3; the lost alignment equality of finding 13;
   the e-graph's mint-table congruence.
4. **Correct output types may identify minted alignments, never rename catalog
   ones.** *Undecided:* what "same type" means for an optimized plan.
   *Options:* types equal up to renaming (a bijection); any substitution; any
   substitution that maps catalog alignments to themselves. *Chosen:* the last.
   Removing `[true]` merges the filter's minted alignment with its input's: for
   `(students[true].{s: students} | it)[true]` the original type is
   `{s: S @ (A,)} @ (C,)`, with C minted by the outer filter, and the optimized
   one is `{s: S @ (A,)} @ (A,)`. No LQP invariant requires two alignments to
   differ, except that a filter or group mints a fresh one, which the merged
   plan no longer contains. Only the root type is compared; inner nodes' types
   are checked by the invariants. *Depends:* every "same" count.
5. **The optimizer may remove errors but not add them.** *Undecided:* whether an
   optimized plan may fail less often. *Options:* the same errors exactly;
   remove only; free. *Chosen:* remove only. Field shortcuts and pushdown skip
   evaluation the result does not need. This *changes observable behaviour*:
   `courses.{title, x: 1 / 0}.title` fails as built and succeeds optimized.
   Today's semantics are needed-only in one place (`1 / 0 | 2` succeeds, because
   the pipe's body never reads `it`) and not elsewhere. *Depends:* the totality
   guards on the lift rules (finding 5); the "same" column counts removed errors
   as same.
6. **An optimizer-only `OuterFilterNode`** (restrict an outer axis by a
   predicate at a prefix of the cardinality). *Undecided:* how to push a filter
   below a node with deeper fields. *Options:* no pushdown below a projection;
   pushdown by a recursive rewrite of the subgraph; a node that local rules
   push. *Chosen:* the node, because it makes pushdown local and lets the
   e-graph run it. *Depends:* all restrict results.
7. **Rule directions.** *Undecided:* which way each two-way rewrite runs.
   *Options:* for each pair, either direction, or both in an engine that
   tolerates both (the e-graph). *Chosen:* restrictions move towards the leaves
   (so fewer elements are computed above them); field reads move into lifts (so
   one field rather than the whole row is repeated); operators and total
   aggregates move out of lifts (so they run once per zipped row rather than
   once per broadcast element). These are the stats-free heuristics of finding
   7. Pulling a field access *above* a filter (one filter per column) was
   dropped: it is the inverse of pushing the filter below the access, and the
   two together would not terminate. *Depends:* all rewriting-engine results.
8. **Metrics.** *Undecided:* what "better plan" means without statistics.
   *Options:* node count; work measured on data; a cost formula; execution time.
   *Chosen:* node count (shared nodes once), and work measured by executing on
   the test catalog without scans. Node count is the plan's own size; work shows
   what a rewrite saves on real values. Work is measured on the test catalog
   only, so the number is comparable across engines, although 533 generated
   queries return `[]` there and save little. Execution time was not measured:
   the executor is a reference interpreter. *Depends:* every table.
9. **The generated query set and the catalogs.** *Undecided:* how to test
   beyond the corpus. *Options:* a grammar-only generator; a scope-directed one;
   hand-written queries; more catalog data. *Chosen:* scope-directed generation
   (seed 0; 2000 queries, enough for every engine to run in minutes; at least 8
   LQP nodes, so a query has something to rewrite; 20% of failing queries kept,
   so error behaviour is tested without dominating), predicates that usually
   read a field, four reshaped catalogs (seeds 1–4) besides the test catalog, and
   a regression file of hand-written queries. *Depends:* every "generated"
   number and every correctness count.
10. **E-graph costs.** *Undecided:* how extraction chooses without statistics.
    *Options:* tree size; a depth-weighted cost; exact DAG-aware extraction.
    *Chosen:* tree size (egg's default) and depth-weighted with fan-out 4 (a
    node at depth n costs 4ⁿ: each list assumed to hold 4 elements, a round
    figure near the test catalog's 2–3; other values were not tried). Exact DAG extraction is NP-hard and was not
    needed at these sizes. *Depends:* C and D results.
11. **Equal cardinality is taken to mean equal shape** (finding 6). *Undecided:*
    how a rule tests that two nodes have the same list lengths. *Options:*
    compare cardinalities; prove it from node structure; do not rewrite where
    it matters. *Chosen:* compare cardinalities, because it holds for today's
    nodes and is local. *Depends:* donor simplification, `binary_out_of_lift`,
    `lift_of_lift`, `identity_projection`, `field_of_projection`, all restrict
    rules, structural minting.
12. **Which operators are total.** *Chosen:* `+ - * = != < <= > >= and or`,
    unary `-` and `not`, and `count sum any all`. `/` and `%` (zero divisor) and
    `min max avg` (empty input) are partial. Overflow is not considered (Python
    ints do not overflow; a float that overflows becomes `inf`), except that
    folding skips any `ArithmeticError`. *Depends:* the lift rules' guards.
13. **Literal identity.** *Chosen:* two literals are the same node when their
    Python type and `repr` agree, so `1`, `1.0`, `true`, `0.0` and `-0.0` are
    all distinct. *Depends:* CSE; the `-0.0` fix.
14. **What counts as a query error.** *Chosen:* the executor's
    `AssertionError` (aggregates of an empty list) and `ArithmeticError`
    (division by zero). Any other exception is a harness crash. *Depends:* the
    error comparisons.

## Open questions

1. **Should alignments be minted structurally in the real LQP** (Decision 3),
   with the builder's alignments becoming the constructors'? That changes the
   annotator–builder agreement from identity to renaming, and makes every
   rewrite inside a predicate change types above it.
2. **Should `FilterNode` restrict an outer axis** (generalizing it to
   `OuterFilterNode`), or should pushdown below projections and lifts not be
   done?
3. **Is "may remove errors" the intended semantics** (Decision 5)? It decides
   which rewrites need totality guards.
4. **Equal cardinality ⇒ equal shape:** should it become a stated LQP
   invariant, which means the planned `[0]` slice must mint an alignment, or
   should shape-based rules use another test?
5. **Should optimized plans be what the playground and plan graph show,** or the
   builder's plan, or both? Optimized plans contain shared nodes the builder
   never produces (a hash-consed `Scan` read as row and as whole table) and,
   with pushdown, the new filter kind.
6. **Totality as an operator property:** a flag on `BinaryOp`/`AggregateOp`,
   or a separate table in the optimizer?

## Leftover ideas

- **Row-independent predicates.** `Filter(x, Lift(b, x, 0))` keeps all or
  nothing. It cannot be expressed without a conditional node.
- **Group pushdown with alignment inheritance.** Filter-through-group loses
  the `value` alignment equality. A group parameter "value alignment inherited
  from", kept through rebuilds, would preserve it, at the cost of an exception
  to structural minting.
- **Incremental e-matching** (egg's) and an exact DAG extraction (ILP), to tell
  whether the e-graph's cost here is inherent.
- **Proof explanations** for the e-graph (egg's), to make it debuggable.
- **Critical-pair analysis of the rule set**, to check confluence statically.
- **Per-rule property tests:** apply each rule at random positions in generated
  plans, a cheaper and more targeted form of `verify_rules.py`.
- **A top-down strategy that carries demand,** to fold the demand pass into the
  strategy engine.

## Reproducing

On branch `optimizer-prototypes`, from `python/`:

```sh
uv run python -m spike.compare            # the results tables
uv run python -m spike.ablate             # the rule-family table
uv run python -m spike.verify_rules       # per-firing verification
uv run python -m spike.run_regressions    # every engine on the regression queries
uv run python -m spike.confluence         # rule orders
uv run python -m spike.agree              # engines vs A2
uv run python -m spike.run_prune          # demand pass
uv run python -m spike.run_group          # filter through group
uv run python -m spike.stats              # what the generated set exercises
uv run python -m spike.explain 'courses[count(students) > 2].{title}'
uv run python -m spike.gen 2000 > spike/generated.txt   # regenerate the query set
```
