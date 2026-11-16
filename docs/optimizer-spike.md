# Optimizer spike: a logical optimizer for the LQP

A spike, not a design: it answers questions with measured results, and its
code (branch `optimizer-prototypes`) is not meant to merge. The question is
how an optimizer for the LQP should be built, not which rewrites it should
do: how plans are matched, how rewrites are expressed and applied, how rules
are selected and ordered, how termination and confluence are handled, and how
correctness is checked. The optimizer is *logical*: no statistics, no row
counts, no cost model based on data sizes.

Six engines were built over one shared substrate and one rule set. They were
run on three workloads:

- the query corpus;
- 2000 generated queries, each plan executed on five catalogs;
- a complex workload: the 22 TPC-H business questions written in NQL, queries
  over nested data, and generated CTE-style queries of up to 10,500 lines
  ([Complex workload](#complex-workload)).

The [Decisions](#decisions) the spike made on its own are listed at the end,
numbered, for the owner to confirm; [Open questions](#open-questions) are
separate. Three rounds of independent review shaped this document; what they
found is recorded where it changed a result.

Terms used beyond `docs/cardinality.md`'s:

- The *depth* of a cardinality is its length; a node's depth is its type's.
  (`zip_depth` keeps its own meaning: the number of zipped axes.)
- A value's *shape* is its list lengths at every axis: what a lift reads from
  its donor.
- To *restrict* a value at an axis is to keep, at that axis, only the
  elements a bool predicate selects: what a filter does at the last axis, and
  `OuterFilterNode` (below) at an outer one.
- Of a lift's output axes, the first `zip_depth` are its *zipped axes* and the
  rest of the donor's are its *broadcast axes*; the producer's own axes past
  `zip_depth` follow them.
- A *table projection* is a `ProjectionNode` with non-empty cardinality (it has
  an input).
- The *enclosing row* of a correlated filter `inner[k = outer_k]` is the
  row of the projection around it (an order, for `lineitem[l_orderkey =
  o_orderkey]` inside `orders.{...}`); the *inner rows* are the filtered
  table's. A *subquery* is such a filter, or an aggregate over one, nested in
  a projection or another filter.
- To *hoist* a computation is to compute it at a shorter cardinality and lift
  the result: once per inner row instead of once per (enclosing row, inner
  row) pair. (Compilers call this loop-invariant code motion.)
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
- **Minted alignments behave like bound variables, and that decides which
  rewrites are safe.** If a filter mints its alignment from its predicate,
  common-subexpression elimination (CSE) is plain hash-consing, and pushing a
  filter through a projection keeps every alignment. The price comes in two
  forms:
  - a rewrite inside a predicate changes the filter's alignment, and so the
    type of every node above it;
  - a rewrite that reaches the same lists by another route (restricting an
    inner filter or group, pushing a filter below a group) mints a different
    alignment, so the plan loses an alignment equality. That is a type change
    at best and an invariant failure at worst.
- **Only some drivers apply rewrites consistently.** Normalizing constructors
  and Stratego's `innermost` normalize a node before any parent is built; the
  e-graph and Cascades reconcile alignments by unification. These four were
  free of invariant failures on all test queries once the rule set satisfied
  two conditions (finding 3). Sweeps, a worklist driver and path-based
  strategies failed on 1–35% of generated queries.
- **Inconsistent plans fail invariants; wrong values need differential
  testing.** Every inconsistent intermediate plan failed an invariant during
  construction. Bugs that got past the invariants were found by the harness,
  by hand-written queries and by reading the code: `-0.0` merged with `0.0`, an
  unsound case in a rule, lost or renamed alignments. After the fixes, no
  engine returns a wrong value on the 2423 test queries, 28 regression queries
  and 54 complex-workload queries; that is the claim, not more.
- **Measured effect** (normalizing constructors), nodes and work (values the
  executor computes, scans excluded):

  | workload | nodes | work |
  | --- | ---: | ---: |
  | corpus | −15% | −26% |
  | generated | −19% | −25% |
  | TPC-H, summed over 5 catalogs | +2% | −90% |
  | CTE chains, summed over 2–5 catalogs | −98% | −99% |

  On TPC-H the gain comes almost entirely from two rules added after a review,
  plus a generalization of a third: they let the lift rules see that a
  subquery depends only on the inner row, and hoist it (finding 14). Without
  them, the rules saved under 0.1% on TPC-H beyond CSE's 5%. CTE chains collapse to the few views the final selection reads.
- **Joins are the next cost, and which rules run first decides who gets
  them.** An experimental lookup node evaluates a correlated equality filter
  (`inner[k = outer_k]`) by indexing the inner table once. Two pipelines (join
  rules with the hoisting rules, or join rules in a first pass without them)
  each win on different queries; the better one per query takes TPC-H from
  140M to 1.7M values. A stats-free cost chose the better pipeline on 10
  queries and the worse on 7 (finding 15).
- **Scaling** (CTE chains up to 10,500 lines, 35k LQP nodes): normalizing
  constructors make 14–19 rule attempts per node at every size (0.7 s at 35k
  nodes). The worklist driver is quadratic (171 s at 8.7k nodes). Saturation's
  attempts per node grow from 21 to 124 (225 s at 8.7k). Cascades stops on its
  budget from 1,300 lines on, and then optimizes little more than CSE.
- **Recommendation:** start with smart constructors, hash-consing with
  structurally minted alignments, and rules applied in the constructors,
  written as Python `match` functions, plus a separate top-down pass for
  demand. Include the lift reassociation rules: on TPC-H they matter more than
  everything else together. Settle how a correlated equality filter is
  evaluated (a join or lookup node) next; finding 15 suggests that join rules
  will either need more coverage or a choice between plans by cost.

## Setup

### Shared substrate (`nql/optimizer/core.py`)

- **Generic view.** `children(node)`, `params(node)` and `kind(node)` let an
  engine match and rebuild nodes without a case per kind.
- **Smart constructors with type inference (`Interner`).** `mk.lift(p, d, z)`,
  `mk.field_access(x, f)`, `mk.filter(x, pred)` and the rest compute
  `output_type` from their arguments; `mk.rebuild(node, new_children)`
  computes it again. A `GroupByNode`'s type is inferable too: `value` keeps the
  input fields whose names the key does not use.
- **Hash-consing.** With sharing on, a node structurally equal to an existing
  one *is* that node. Literals are compared by Python type and `repr`, so `1`,
  `1.0`, `true`, `0.0` and `-0.0` stay apart; every NaN is one shared object, so
  NaN literals hash-cons although `nan != nan`. Filters and groups mint their
  alignments from their structural key ([Decision 3](#decisions)), so two equal
  filters are one node with one alignment.
- **`OuterFilterNode(input, predicate)`**, an optimizer-only node: a restriction
  at an *outer* axis of a deeper value, where the predicate is at a prefix of
  the input's cardinality. A `FilterNode` is the case where the predicate is at
  the input's whole cardinality. The spike's `OptExecutor` executes it. It is
  what makes filter pushdown local (below).

### The rule set

The same rules, written once as Python functions (`rules_py.py`) and once in
the pattern language (`rules_dsl.py`, 28 rules):

| Family | Rules | What it does |
| --- | --- | --- |
| shortcut | `field_of_projection` | `FieldAccess(Projection{…, f: x, …}, f) → x`. |
| fold | `fold_binary`, `fold_unary` | Evaluate operators on literals; skip a fold that raises. |
| lift | `field_into_lift`, `binary_out_of_lift`, `unary_out_of_lift`, `aggregate_out_of_lift`, `lift_of_lift`, `lift_reassociate`, `lift_common_broadcast`, donor and projection-input simplification, `identity_projection` | Compute before broadcasting: `Binary(Lift(a, d), Lift(b, d)) → Lift(Binary(a, b), d)`, `count(Lift(students, courses)) → Lift(count(students), courses)`. Read a field before broadcasting. Fuse a lift of a lift. Reassociate nested broadcasts so that a computation repeated for every outer row is visible as such (finding 14). A lift reads only its donor's shape and a table projection only its input's, so either can be replaced by a smaller node of the same shape. |
| restrict | `restrict_down` (7 cases), `filter_true` | Push a restriction towards the leaves; drop `[true]`. |

Further rules are *not* in the default set:

- restricting through a filter or group of a deeper axis (`restrict_inner`) and
  filter through group (`rules_extra.py`, finding 13), for reasons in finding 2;
- equi-join recognition (`rules_join.py`, finding 15), an experiment.

The shortcut is the static field-access shortcut `docs/lqp.md` defers. That
section says the table-column case "generally cannot be shortcut at build
time because the column values aren't materialized until execution". This
spike disagrees: in the LQP the column *is* the field's node, so
`FieldAccess(Projection{a: x} from in, "a") → x` needs no values, whatever the
projection's cardinality. `_project` assembles rows from the columns and
`_field_access` takes the column back out, unchanged.

Filter pushdown needs no rewriting of the predicate. In the single-tier LQP
the predicate is a bool value at the filtered cardinality, wherever it was
computed from. Filtering a projection is restricting each of its fields and
its input by that same predicate:

```text
Filter(Projection{f1: x1, f2: x2} from in, pred)
  → Projection{f1: OuterFilter(x1, pred), f2: OuterFilter(x2, pred)} from Filter(in, pred)
```

Each `OuterFilter` then moves down on its own:

- through a binary operator, restricting both operands;
- through a field access, restricting the producer;
- through a lift, restricting the producer at a zipped axis and the donor at a
  broadcast one;
- through an aggregate, restricting the operand at an axis outside the fold.

At a node at the predicate's cardinality it is a plain `FilterNode`, which the
same rules keep pushing. It stops where no case applies: at a scan, at an axis
of a lift's producer past the donor's, or at a filter or group. A global
operation, *restrict this subgraph to these rows*, has become a node that local
rules push through, which also works in the e-graph.

Which axis a rule applies to is decided from cardinalities, not node identity.
With hash-consing, `courses.{nested: courses}` reads one `Scan(courses)` node
twice: as the row (zipped) and as the whole table (broadcast). Restricting the
row must restrict the donor of `Lift(Scan(courses), Scan(courses), 0)`, not its
producer. Substituting the filtered node for `courses` wherever it appears would
filter both.

### Harness (`spike/`)

- `harness.py` plans a query, optimizes it (60 s limit), and executes both
  plans on five catalogs: the test catalog and four copies with the same types
  and reshaped data (`catalogs.py`). The copies have tables of 0–7 rows, nested
  lists of differing lengths, and changed values: zero, negative and huge ints;
  zero, negative and huge floats; flipped bools; other strings. The test
  catalog alone has 3 rows in every top-level table and equal-length nested
  lists, which would hide a rewrite that read the wrong donor. Comparisons:
  - results exactly (`strict_equal`: `1`, `1.0` and `true` differ, `-0.0` and
    `0.0` differ, lists and struct fields in order);
  - errors by kind and message; any exception counts as an error;
  - output types up to a substitution of alignments that maps every catalog
    alignment to itself ([Decision 4](#decisions)).
- `gen.py` generates queries over the test catalog. It is scope-directed: it
  tracks the input frames and the fields in them, so names usually resolve,
  and filter predicates usually compare a field of the element. It keeps
  queries that annotate and have at least 8 LQP nodes; 20% of queries that fail
  at execution are kept, to test that the optimizer adds no error.
  `generated.txt` is 2000 queries, seed 0:
  - 85% of filter predicates read data;
  - 152 queries contain a lift with `zip_depth > 0`, 152 a projection over a
    value projection, 346 a struct literal read back by field;
  - some filter nested lists that an enclosing filter then restricts;
  - some use 320-digit and negative ints;
  - 18 fail on the test catalog, 543 return an empty list.

  Earlier versions are not in the repo. A grammar-only one accepted about 0.1%
  of attempts and found nothing. A second found most bugs, but about 70% of its
  filters had constant predicates, which inflated the filter-pushdown gain and
  the unsafe drivers' failure rates. Each review found shapes the generator
  lacked, and each was added.
- `regressions.txt` holds every query on the test catalog that exposed a bug
  in this spike (28); `run_regressions.py` runs every engine on it.
  `workload/regressions_tpch.txt` holds one on the TPC-H catalog.
- `verify_rules.py` checks each rule firing on its own, for both rule sets and
  on all five catalogs: the matched node and its replacement evaluate the same,
  or the replacement fails only where the original does.
- Metrics: LQP node count (each shared node once), and *work*: every list
  element and scalar of every node's result, each node evaluated once, on the
  test catalog, not counting `ScanNode`s (catalog lookups). Work is a
  measurement on one dataset, not a cost model.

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
    and total_binary(m.o, m.mk.type_of(m.a).element, m.mk.type_of(m.b).element),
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
  `Filter(x, true) = x` identifies the filter's alignment with x's. An alignment
  from outside the e-graph (the catalog's) is kept as the representative, so
  merges never rename a catalog alignment.
- A minted alignment is a function of its key, so when merges make two keys
  equal, what they minted is unified as well: congruence closure for
  alignments.
- Extraction picks one e-node per class by cost and builds LQP nodes with the
  class's canonical type. An e-node is not extractable when its node would
  break an invariant under that type, such as a filter whose minted alignment
  has been identified with its input's.
- Two costs: tree size, and *depth-weighted*, where a node at depth n costs 4ⁿ:
  every list is assumed to hold 4 elements, the *fan-out*.

**D, Cascades-style memo** (`cascades.py`), on the e-graph's data structure.
Exploration is top-down and on demand (a child group is explored only when a
rule's pattern looks into it), and each rule is applied at most once per group
expression. There is no congruence closure after merges. Exploration is
bounded by budgets on e-nodes, rule applications and pattern bindings.

## Results

Every distinct query in `python/tests/queries.py` (423), and the 2000 generated
queries, optimized and executed on five catalogs:

- *Same* also counts a query whose original plan fails and whose optimized plan
  succeeds ([Decision 5](#decisions)); there were 8 such generated queries for
  A2.
- *Crash* means the optimizer failed a node invariant.
- *Wrong* counts different values, types or errors, and added errors. It
  includes one generated query that fails either way, with a different error
  each time (finding 5).
- Node and work changes are over the queries that did not crash.
- Times are the optimizer's own, in CPython on this container. They varied by
  up to 2× between runs; they show orders of magnitude only.

### Corpus (423 queries)

| engine | same | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 423 | 0 | 0 | −2.0% | −0.7% | 0.08 |
| A1 bottom-up sweeps | 423 | 0 | 0 | −14.8% | −26.4% | 0.20 |
| A2 normalizing constructors | 423 | 0 | 0 | −14.8% | −26.4% | 0.13 |
| A3 worklist + rebuild above | 423 | 0 | 0 | −14.7% | −26.4% | 0.15 |
| B innermost | 423 | 0 | 0 | −14.8% | −26.4% | 0.39 |
| B fixpoint(bottom_up) | 423 | 0 | 0 | −14.8% | −26.4% | 0.42 |
| B outermost | 407 | 16 | 0 | −15.2% | −25.9% | 0.39 |
| C e-graph, tree size | 423 | 0 | 0 | −15.4% | −9.0% | 0.63 |
| C e-graph, depth-weighted | 423 | 0 | 0 | −15.4% | −26.7% | 0.51 |
| D Cascades, depth-weighted | 423 | 0 | 0 | −15.3% | −26.6% | 0.47 |

### Generated (2000 queries)

| engine | same | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 2000 | 0 | 0 | −4.0% | −1.3% | 0.25 |
| A1 bottom-up sweeps | 1939 | 60 | 1 | −17.8% | −24.6% | 0.91 |
| A2 normalizing constructors | 1999 | 0 | 1 | −18.5% | −25.1% | 0.66 |
| A3 worklist + rebuild above | 1982 | 17 | 1 | −18.3% | −25.0% | 1.27 |
| B innermost | 1999 | 0 | 1 | −18.5% | −25.1% | 1.95 |
| B fixpoint(bottom_up) | 1940 | 59 | 1 | −17.8% | −24.6% | 1.95 |
| B outermost | 1300 | 699 | 1 | −18.8% | −24.5% | 1.56 |
| C e-graph, tree size | 1999 | 0 | 1 | −19.9% | −20.4% | 3.12 |
| C e-graph, depth-weighted | 1999 | 0 | 1 | −19.2% | −24.2% | 3.99 |
| D Cascades, depth-weighted | 1999 | 0 | 1 | −19.2% | −24.2% | 2.27 |

Without `filter_true`, the one default rule that removes a minted alignment, A1
and A3 pass all 2000 generated queries.

### Which rules matter (A2)

Each row includes hash-consing.

| rules | corpus nodes | corpus work | generated nodes | generated work |
| --- | ---: | ---: | ---: | ---: |
| all | −14.8% | −26.4% | −18.5% | −25.1% |
| without shortcut | −9.8% | −20.4% | −6.3% | −9.4% |
| only shortcut | −7.4% | −5.5% | −10.8% | −9.9% |
| without fold | −9.5% | −25.8% | −14.2% | −24.1% |
| only fold | −6.7% | −1.2% | −5.7% | −1.5% |
| without lift | −12.4% | −6.0% | −9.4% | −8.8% |
| only lift | −5.7% | −20.1% | −5.4% | −10.2% |
| without restrict | −15.1% | −26.5% | −16.9% | −21.6% |
| only restrict | −1.6% | −0.6% | +0.7% | +1.8% |

The families depend on each other. Restrict alone makes generated plans
*bigger*: a pushed filter becomes one restriction per field, until the shortcut
removes the projection. With the other families, restrict gains 2 points of
nodes and 3–4 of work.

Most frequent firings on generated queries:

| rule | firings |
| --- | ---: |
| `restrict_down` | 1736 |
| `field_of_projection` | 1427 |
| `simplify_donor` | 1103 |
| `binary_out_of_lift` | 909 |
| `simplify_projection_input` | 873 |
| `field_into_lift` | 654 |

Every generated query saturated in the e-graph, at most 151 e-nodes.

## Complex workload

The owner asked for complex and very complex queries, up to production scale.
The workload (`spike/workload/`) has five parts:

- **A TPC-H-shaped catalog** (`tpch.py`): region, nation, supplier, customer,
  part, partsupp, orders, lineitem, with TPC-H's column names, at toy scale (87
  line items), and four further catalogs from other seeds. Dates are ints
  `yyyymmdd`. Plus `customer_orders`: the same customers with their orders
  nested, each order with its line items nested.
- **The 22 TPC-H business questions in NQL** (`tpch_queries.py`), written from
  the questions with constants adapted to the data ([Decision 15](#decisions)).
  4–23 lines and 22–149 LQP nodes each.
- **Four queries over the nested catalog,** the shape SQL needs joins and
  `GROUP BY` for and NQL reaches by paths.
- **Generated CTE chains** (`big.py`). Long production SQL is mostly a chain of
  CTEs. The NQL form is a struct literal whose items are definitions read by
  later items by name, as CTEs are, followed by a projection selecting five of
  them. Definitions are filters, projections with computed and correlated
  columns, groups, `any` over a correlated filter (SQL's semi-join), and scalar
  aggregates. Sizes run from 10 to 3200 definitions: 35 to 10,500 lines, 124 to
  35,000 LQP nodes. Unselected definitions are dead, as unused CTEs are in real
  workloads.
- **A dashboard:** all 26 TPC-H and nested queries as fields of one struct (245
  lines, 1438 nodes).

All 54 queries give the same results under every engine that ran on them
(`scale.py`; TPC-H, nested and dashboard queries and the smallest generated
size on five catalogs, larger generated queries on two). Work below is summed
over every catalog a query ran on: on the first catalog alone several TPC-H
queries are vacuous (Q8, Q12, Q20 and Q21 return `[]`).

### What NQL could not express

Every TPC-H question could be written, but with these gaps (language feedback,
not changes):

| Gap | Questions | Workaround |
| --- | --- | --- |
| No join operator | all multi-table ones | A correlated filter, `lineitem[l_orderkey = o_orderkey]` inside a projection over `orders`: a nested loop over a lift of the inner table to every outer row. |
| No single-row slice (`[0]`) for a scalar subquery | Q2, Q7, Q8, Q9, Q10, Q18 | A number: `sum` over the one-element list. A text value stays a list, so it cannot be a group key (`max` on text is rejected). Q7 writes its two directions as two groups; grouping by nation keys fetched with `sum`, as Q9 does, would also work. |
| No `ORDER BY` / `LIMIT` | Q1–Q3, Q10, Q18, Q21 and others | Dropped. |
| No `LIKE` / `SUBSTRING` | Q2, Q9, Q13, Q14, Q16, Q20, Q22 | The catalog has a separate column to compare (`p_color`, `c_phone_prefix`), or an `or` chain. |
| No `CASE` | Q8, Q12, Q14 | A filter inside the aggregate: `sum(value[brazil].volume)`. |
| No flatten | N3 | A group of a nested path groups each inner list separately: N3's ship modes come out per customer, per order, not per segment. |
| No table aliases | Q17, Q21 (self-joins) | Rename the outer columns with a projection first; otherwise the inner table's input frame shadows them. |
| A sibling named like a field shadows the field for later siblings | N1 | Rename the sibling. |
| `sum` of no rows is 0, not NULL | Q20 | Require a row explicitly (`count(...) > 0`), where SQL's comparison with NULL would exclude it. |
| `avg` / `min` / `max` fail on an empty list | Q2 | Filter on `count(...) > 0` first. |
| No dates or intervals | Q1, Q3–Q10, Q12, Q14, Q15, Q20 | Ints `yyyymmdd`; `EXTRACT(YEAR)` is `/ 10000`; intervals are literal bounds. |
| `EXISTS`, `IN`, `COUNT(DISTINCT …)` | many | `any(t.(cond))`, `not any(...)`, `or` chains, `count(group(t, by: {k}))`: expressible, not gaps. |

Constants were adapted to the toy data beyond what the table lists: date windows
widened (Q4, Q5, Q10, Q12), Q16's type predicate and Q17's container predicate
dropped.

### How the engines scale

CTE chains, averages over three seeds per size (`(1)`: one seed; `—`: not run,
after the engine exceeded 120 s on a smaller size). Other experiments ran at the
same time, so timings are noisy; attempts per node are the reliable measure.

| defs | lines | nodes | CSE | A1 | A2 | A2 + prune | A3 | B innermost | C e-graph | D Cascades |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 35 | 124 | 0.00 s | 0.01 s | 0.00 s | 0.00 s | 0.04 s | 0.01 s | 0.03 s | 0.01 s |
| 50 | 162 | 542 | 0.00 s | 0.02 s | 0.01 s | 0.01 s | 0.66 s | 0.04 s | 0.31 s | 0.09 s |
| 200 | 644 | 2111 | 0.02 s | 0.05 s | 0.04 s | 0.04 s | 10 s | 0.21 s | 3.6 s | 0.43 s |
| 400 | 1286 | 4288 | 0.03 s | 0.16 s | 0.10 s | 0.08 s | 43 s | 0.44 s | 17 s | 0.91 s |
| 800 | 2611 | 8745 | 0.09 s | 0.27 s | 0.16 s | 0.23 s | 171 s (1) | 0.89 s | 225 s (1) | 2.0 s |
| 1600 | 5267 | 17565 | 0.36 s | 0.75 s | 0.54 s | 0.61 s | — | 2.2 s | — | 3.3 s |
| 3200 | 10500 | 35173 | 1.2 s | 1.9 s | 0.71 s | 1.6 s | — | 3.5 s | — | 4.8 s |

Rule attempts and memo sizes:

| defs | nodes before | A2 attempts per node | A2 nodes after | e-graph attempts per node | e-graph e-nodes | Cascades nodes after | CSE nodes after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 124 | 19 | 89 | 21 | 180 | 86 | 114 |
| 50 | 542 | 18 | 132 | 43 | 918 | 124 | 435 |
| 200 | 2111 | 17 | 158 | 64 | 3.7k | 152 | 1586 |
| 400 | 4288 | 17 | 169 | 82 | 8.3k | 1094 (budget on 1 of 3) | 3042 |
| 800 | 8745 | 16 | 149 | 124 | 24k | 5702 (budget) | 5980 |
| 3200 | 35173 | 14 | 239 | — | — | 22226 (budget) | 22228 |

- Normalizing constructors are linear: 14–19 rule attempts per node at every
  size.
- The worklist driver is quadratic, because each rewrite rebuilds everything
  above it.
- Saturation is superlinear: naive re-matching of every class every iteration,
  and an e-graph that grows to 2.7 e-nodes per original node.
- Cascades stops on its budget from 400 definitions on. Its plans are then
  about what CSE alone gives (22,226 against 22,228 nodes at 3200 definitions),
  because exploration ends before it reaches the selection at the root.

On these chains every engine that finishes produces 90–240 nodes from up to
35,000: the final projection reads five definitions, the field shortcut
replaces each access by the definition's node, and everything else is
unreachable. CTE-heavy queries are dominated by dead-definition elimination,
which falls out of the shortcut rule and DAG reachability, with no separate
pass.

### Which rewrites matter on the complex workload

Work summed over the catalogs each query ran on:

| workload | builder | CSE | A2 | e-graph |
| --- | ---: | ---: | ---: | ---: |
| TPC-H (22) | 139.8M | 132.6M | 14.1M | 12.7M |
| nested (4) | 171k | 151k | 174k | 151k |
| dashboard | 140.0M | 132.3M | 12.7M | 11.2M |
| CTE chains (27) | 127.1M | 68.9M | 1.75M | — |

Per TPC-H query (`spike/workload/tpch_work.py`, five catalogs), the lift
reassociation rules of finding 14 account for nearly all of it:

| query | builder | CSE | A2 without reassociation | A2 |
| --- | ---: | ---: | ---: | ---: |
| Q2 | 1,248,509 | 1,248,134 | 1,248,374 | 17,708 |
| Q7 | 12,443,074 | 8,033,681 | 8,034,311 | 121,754 |
| Q8 | 108,543,990 | 108,543,990 | 108,544,996 | 344,248 |
| Q11 | 97,052 | 96,977 | 97,163 | 12,643 |
| Q16 | 88,030 | 88,030 | 88,281 | 23,471 |
| Q5 | 5,270,842 | 5,270,842 | 5,272,675 | 5,658,967 |
| Q10 | 3,874,893 | 3,874,893 | 3,876,772 | 3,197,696 |
| Q20 | 4,515,569 | 2,335,474 | 2,332,732 | 1,489,114 |
| Q21 | 1,433,872 | 843,286 | 789,719 | 1,235,532 |
| all 26 | 139,965,409 | 132,734,695 | 132,683,449 | 14,323,178 |

Without reassociation the rules add nothing to CSE on TPC-H. With it, work
falls 90%, but some queries get worse: Q5 by 7%, and Q21 from 0.84M (CSE) to
1.24M. A hoisted computation runs for every inner row even where no outer row
needs it, and the work metric counts every value a lift materializes. An
executor that broadcast lazily would not pay that.

On the nested queries the rules make work 2% *worse* than the builder's plan,
and 15% worse than CSE alone; N1 goes from 29k (CSE) to 52k. Filter pushdown
restricts each column of a projection separately where the original filtered
its rows once; choosing by cost (the e-graph) avoids it.

What remains on TPC-H after reassociation (Q5, Q10, Q20, Q21) is genuine
pairwise equality between outer and inner rows: a join. Finding 15 measures
what evaluating it by lookup would buy.

## Findings

### 1. Types are a derived analysis; let constructors compute them

Every node's type follows from its children and parameters, plus minted
alignments. The builder computes these types from the annotator. An optimizer
needs the same computation from the node's own inputs, because a rewrite
produces nodes the annotator never saw. With inference in the constructors, a
rule says what to build, never what type it has. The `__post_init__`
invariants then check every rewrite as it happens, and a type that changes
below a node reaches every node above it when they are rebuilt.

### 2. Minted alignments are bound variables

A filter or group mints a fresh alignment, and every node computed from its
rows carries that alignment in its cardinality: the filter binds it, nodes
above refer to it. Consequences:

- **Equality is up to renaming.** Two builder filters with the same input and
  predicate are equal values with different alignments, so CSE has to rename one
  to the other in every node above. If instead the alignment is a function of
  the filter's structure ([Decision 3](#decisions)), equal filters mint the same
  alignment, and CSE is plain hash-consing.
- **Some rewrites change a bound alignment.** `Filter(x, true) → x` replaces the
  filter's alignment with x's. With structural minting so does *any* rewrite
  inside a predicate, because the predicate is part of the key. Every node above
  then has a new type.
- **Some rewrites lose an alignment equality.** Restricting a projection keeps
  alignments: every value restricted by one predicate at one axis gets one
  alignment. But a rewrite that rebuilds an inner filter or group from
  different inputs mints it a different alignment, although its lists are the
  same as before. Examples: restricting through an inner filter, through an
  inner group, or pushing a filter below a group (finding 13). The original
  shared that alignment with every other reader of the inner node; the rewrite
  does not. In the output type that is a lost equality, which the harness
  reports as a type mismatch (values equal). Where the old and new alignment
  meet in one projection, it is an invariant failure. Under structural minting
  these rewrites cannot be expressed safely without letting a node inherit an
  alignment through rebuilds, so they are out of the default rules.

### 3. Rewrites apply to DAG nodes, consistently, or invariants fail

In a tree, rewriting one occurrence of a subterm is legitimate. In the LQP,
occurrences of a node are tied together by the alignments in their types.
`courses[p].{title}` reads the filter twice, through `FieldAccess(filter,
"title")` and as the projection's input. A strategy that rewrites inside `p`
along one path (Stratego's `one`, and `outermost`, which is built from it)
rebuilds the field access with the filter's new alignment and leaves the
projection's input with the old one. The projection's invariant fails. That is
B outermost's 16 corpus failures, with rules that each keep the type of the
node they rewrite.

Drivers that rewrite whole nodes (A1, A3, `fixpoint(bottom_up)`) rebuild every
occurrence of the node they rewrite, but they also build new nodes from nodes
not yet visited in the current sweep. `filter_true` caused all their failures
on the current generated set:

- One sweep rewrites `Filter(staff, true) → staff` at one node.
- An earlier rule in the same sweep had already built `FieldAccess(Filter(staff,
  true), "name")` from the old form.
- A `Projection{name: …} from staff` then mixes the two alignments.

Forwarding rewritten nodes to their replacement does not fix it (A1 with
forwarding still fails), and rebuilding everything above the rewritten node does
not either (A3). The sibling `Filter(FieldAccess(staff, "name"), true)` is not
above it, but uses the same alignment. On an earlier generated set a sweep also
failed without `filter_true`, when a rule built a node from a filter whose
predicate the same sweep rewrote later.

Normalizing constructors (A2) and `innermost` (B) are the same discipline: a
node is in normal form before any parent is built, and its normal form depends
only on its structure, so every node that shares an alignment is normalized the
same way. That argument needs two conditions on the rules, each found by a
review's queries:

1. **A rule that removes a minted alignment must match every node kind that
   mints it.** `filter_true` first matched only `FilterNode`. On
   `students.{f1: courses.{lectures}[true]}` it removed the input's filter but
   not the `OuterFilterNode` of the nested `lectures` field, which shares its
   alignment.
2. **No rule may rebuild a minted node from different inputs** (finding 2). The
   inner-filter restriction did, and failed on `courses.{t: title, q:
   courses.{lectures, title}[title != "a"]}[t != "Mead"]`.

The e-graph and Cascades never destroy a form and reconcile alignments by
unification. They passed every query, including those two.

None of these failures produced a wrong value. The cause is structural minting
([Decision 3](#decisions)) together with rules that change a minted alignment,
not single-tier as such. With builder-assigned alignments, a predicate rewrite
would keep the filter's alignment, and only `filter_true` and CSE would change
alignments.

### 4. Invariants catch inconsistency; differential testing catches the rest

Every inconsistent intermediate plan failed a node's `__post_init__` check (or
`relative_field_type`'s prefix check) while it was being built: a cardinality
that should have started with another did not. These kinds of bug got past the
invariants:

- *Lost or renamed alignments in output types*: the e-graph making a minted
  alignment the representative of a catalog one; rewrites that rebuild a minted
  node (finding 2). The harness caught them once it required catalog
  alignments to map to themselves; its first version accepted any substitution.
- *`-0.0` merged with `0.0`* by hash-consing, in every engine; and NaN literals
  that never hash-consed, so the e-graph never saturated on them. Found by
  reading the code.
- *An unsound rule case*: filter-through-group re-aggregated over elements an
  aggregate that folded the group axis (finding 13). Found by hand-written
  queries; the generator never produced the shape.
- *Partiality*: hoisting `+`, `-` or `*` with a huge int and a float can raise
  `OverflowError` (finding 5). Found by reading the code.
- *Non-termination*: Cascades diverged on `{a: results.{*}, b: results[true]}`
  (finding 9). Found by a review's fuzzing; the harness then had no timeout.

The corpus found only the `outermost` problem. Generated queries on reshaped
catalogs found most of the rest, and each review found shapes the generator
then gained. Per-firing verification (`verify_rules.py`: 19,071 firings, both
rule sets, five catalogs, none failing) names the guilty rule. A planted bug,
dropping the totality guard of `aggregate_out_of_lift`, was caught at 31
firings. One was on the corpus query `students[cohort = max(students.cohort)]`
with `students` empty; on the test catalog alone it was caught once.

### 5. Partial operators limit where computation may move

`/` and `%` raise on zero, `min`, `max` and `avg` on an empty list, and `+`, `-`
and `*` when a Python int too large for a float meets a float. Hoisting
`Binary(Lift(a, d), Lift(b, d))` to `Lift(Binary(a, b), d)` evaluates the
operator on `a` and `b` even where the donor has no rows:
`courses[false].(1 / 0)` succeeds and returns `[]`, its hoisted form raises. The
lift rules are therefore limited to total operators ([Decision 12](#decisions)).
Folding skips any `ArithmeticError`.

The other direction is allowed ([Decision 5](#decisions)) and happens more than
pushdown alone. `field_of_projection`, donor simplification and
projection-input simplification delete evaluation outright:
`courses.{title, x: 1 / 0}.title` fails as built and succeeds optimized.

Evaluation order changes too. In one generated query a struct literal has two
fields that both fail; the original plan raises `avg of empty input`, the
optimized one `max of empty input`. The query fails either way. Whether the
error a failing query reports is part of its meaning is
[Question 3](#open-questions).

An optimizer needs totality as a property of each operator, in `ops.py`, read
the same way everywhere.

### 6. Shape-only edges and the equal-cardinality assumption

A lift reads only its donor's shape, and a table projection only its input's.
Every guard that asks "same shape?" is answered from types, on the assumption
that **two nodes with equal cardinalities have equal shapes**
([Decision 11](#decisions)). These rules rely on it:

- donor simplification (`Lift(p, Projection(…) from in) → Lift(p, in)`);
- `binary_out_of_lift` (two donors of equal cardinality are interchangeable);
- `lift_of_lift`;
- `identity_projection`;
- `field_of_projection` (a column has its projection input's lengths);
- structural minting;
- all restrict rules.

For today's nodes no counterexample turned up on the test catalogs. That is
weak evidence: every list in the test catalog has its own alignment, and the
reshaped catalogs keep the types. And the assumption is not something
`docs/cardinality.md` promises: alignments "are never compared to decide which
rows two values pair by". The planned slice `[0]` would break it:
`courses[0].lectures` and `courses[2].lectures` would both be at `(L,)` with
different lengths. A wrong-length shape source would not always fail loudly
either: `_project` indexes columns without a strict zip, so
`identity_projection` could truncate silently.

### 7. Without statistics, rule orientation is the cost model

The rewriting engines (A, B) bake in heuristics: compute before broadcasting,
read fields early, filter early. The e-graph has to state them as a cost. Tree
size cannot see the main gain: `Lift(count(students), courses)` has as many
nodes as `count(Lift(students, courses))` but does |courses| times less work.
Tree-size extraction therefore loses most of the work saving (−9.0% vs −26.4%
on the corpus). The depth-weighted cost recovers most of it. It assumes every
axis has a constant fan-out, and filter pushdown would need a second assumption
(a filtered axis is smaller) to be chosen at all. With tree size the e-graph
actually undoes a pushdown (finding 11).

For the rewrites tried here, the e-graph found slightly smaller plans: on
generated queries, tree size −19.9% nodes and depth-weighted −19.2%, against
A2's −18.5%. Both saved less work (−20.4% and −24.2% against −25.1%). On TPC-H
and the dashboard the e-graph saved slightly more (finding 15 shows where a
choice by cost matters most). On the
nested queries the e-graph did better on both (−11.6% nodes and work, against
A2's −4.5% and +2.0%). Pushdown can cost work, and choosing by cost avoids it
there. Tree costs count a shared class once per use, and exact DAG-aware
extraction is NP-hard; neither was a problem at these sizes.

### 8. E-graphs: what NQL adds

Four things beyond egg's standard design:

- alignment unification as part of the class analysis;
- congruence closure over minted alignments: the mint table is re-canonicalized
  after merges; without it, a generated query of an earlier set failed;
- a rule for which alignment represents a unified set (the catalog's), or output
  types rename catalog alignments;
- extraction that knows the invariants: a filter whose minted alignment has been
  identified with its input's cannot become a `FilterNode`. The class then also
  contains the filter's input, since the identification came from a merge with
  it (`Filter(x, true) = x`). The code asserts rather than proves that every
  class keeps an extractable member.

All rules here are oriented, so saturation terminated on all 2000 generated
queries (at most 151 e-nodes). A commutative or associative rule would change
that. On the complex workload saturation stayed below its node limit too, but
at 8.7k original nodes it needed a million rule attempts and three minutes.

### 9. Cascades vs saturation

On the same rules and data structure, Cascades gave the same plans as the
e-graph on the generated set, with fewer rule attempts and in less time (2.3 vs
4.0 ms per query). Counted the same way, one attempt per rule whose root kind
matches an expression, the earlier generated set took 265k attempts against
saturation's 411k.

Its weaknesses showed elsewhere:

- **Exploration need not terminate.** Without congruence closure, a rule can
  keep firing on congruent duplicates it created itself.
  `{a: results.{*}, b: results[true]}` grows a chain of `Filter(Filter(…, true),
  true)` forever. Each rule applies once per expression, but every application
  makes a new expression. A review found this by fuzzing (5 of 12,400 generated
  queries); it now stops on a budget.
- **Without congruence closure the memo grows with duplicates:** 89k against
  46k e-nodes on the earlier set.
- **On large plans the budget ends exploration before it reaches the plan's
  root.** From 400 CTE definitions on, its plans are about what CSE alone
  gives: 22,226 nodes at 3200 definitions, against CSE's 22,228 and A2's 239.

The saturation here is naive, re-matching every class every iteration rather
than incrementally as egg does, so its numbers overstate saturation's inherent
cost.

### 10. Rule-writing ergonomics and debuggability

- Hand-written `match` functions: about 240 lines. `restrict_down` covers 7
  cases and `simplify_donor` 5. Python's `match` with class patterns is already
  a pattern language, and guards and replacements are ordinary code.
- Pattern language: 28 rules in about 220 lines, plus 270 lines of matcher and
  templates. 10 of the 28 need a Python function as replacement, because a
  projection has a variable number of fields or a literal has to be evaluated.
  The gain is that one rule runs in every engine and can be listed, counted and
  traced by name with its bindings (`spike/explain.py`).
  `explain_failure(pattern, node)` says where a pattern stopped matching.
- Keeping two copies of a rule set in step is itself a source of bugs. A review
  found the pattern-language set missing two cases of the Python set; engine
  agreement (finding 11) had not caught it, because no test query had the
  shape.
- The e-graph is the hardest to explain. Why an extracted plan looks the way it
  does needs a proof of equivalence (egg's explanations), which was not built.
  Cascades is easier: each merge comes from one rule applied to one expression.

### 11. The rule set is confluent in practice; engines differ only by cost

- Normalizing constructors with the rule list in 9 orders (the given order and 8
  random permutations) reached one normal form for every one of the 2423 queries
  (`spike/confluence.py`; plans compared as text with alignments named in order
  of appearance). Rule order is not a tuning knob for this rule set. A
  critical-pair check would turn the observation into a proof.
- `innermost` over the pattern-language rules produced exactly A2's plan on all
  2423 queries. Two independently written rule sets agree on every shape the
  queries contain, which is evidence for the translation but not proof (finding
  10).
- The e-graph's plan differs from A2's on 18% (depth-weighted) to 32% (tree size)
  of queries, smaller in some, larger in others: choices by cost. With tree
  size, the e-graph undoes a pushdown. `students.{n: name, c: cohort}[c >= 2024]`
  keeps the filter above the projection (8 nodes) rather than below it (9
  nodes): a cost that counts nodes says filters should not move towards the
  leaves.

### 12. Demand needs its own pass

Normalizing constructors rewrite a node when it is built, before any of its
consumers exist, so they cannot drop what no consumer reads. Dead-field
elimination needs the opposite direction: a top-down pass that collects the
consumers' demand on every node and rebuilds projections without the fields
nobody demands (`demand.py`).

A demand is the whole value, or a demand per field. The empty demand asks only
for the shape, which is what a lift's donor, a table projection's input and
`count` read. So `group(…).{n: count(value)}` demands no field of the grouped
elements, and the group input's projection loses its non-key fields. Nodes no
longer demanded must not be rebuilt at all: they can read a field the pass just
dropped. Generated queries found that crash.

Normalize, prune, normalize: generated −19.8% nodes, −27.1% work, against −18.5%
and −25.1% without the pass. The corpus barely changes (2 fields). An optimizer
is therefore at least two passes in opposite directions, bottom-up
normalization and top-down demand, repeated if either enables the other. On CTE
chains the shortcut already removes the dead views, and pruning adds little.

### 13. Some rewrites need a sub-derivation

A *sub-derivation* is a rewrite whose replacement needs a second, recursive
rewrite of part of the plan, done inside the rule.

Filter through group: `Filter(GroupBy(x, key), pred)`, where `pred` reads the
group rows only through key fields, equals `GroupBy(Filter(x, pred_x),
Filter(key, pred_x))`. `pred_x` is `pred` translated to one value per element
of x: `FieldAccess(group, k)` becomes `FieldAccess(key, k)`, and a lift onto the
groups becomes a lift onto the elements. The translation is a recursive
function inside the rule. It fails on any other read of the group (`value`, the
whole row) and on an aggregate that folds the group axis.

The first version missed that last case. It translated `{g: group(results, by:
{grade})}.{r: g[grade * 4 > sum(g.grade)]}`, where `sum` folds over the groups,
into a sum over the elements, which differs whenever a group has more than one
element. A review found it by hand.

Fixed, the rule is value-correct on every test query, but it rebuilds the group
from a filtered input, so its nested `value` alignment is new (finding 2). The
plan loses the equality with the original group's `value` alignment. That is a
type mismatch on one regression query, and an invariant failure on 7 of 2000
generated queries, where the old and new `value` meet in one projection. It is
therefore not in the default rules. It would need a group that inherits its
`value` alignment through rebuilds, an exception to structural minting.

### 14. Hoisting what does not depend on the outer row

A correlated subquery nested in another is evaluated for every combination of
the rows around it. In `lineitem[any(orders.(o_orderkey = l_orderkey and
any(customer.(c_custkey = o_custkey and c_acctbal > 0.0))))]`, the inner
`any(customer.(...))` depends only on the order. Yet it is computed at
cardinality (line items, orders, customers): once per (line item, order) pair.
Its operands are lifts whose donors are themselves lifts, `Lift(customer,
Lift(orders, lineitem, 0), 0)`. So `binary_out_of_lift` never sees two lifts of
one donor, and `aggregate_out_of_lift` never sees an aggregate at its donor's
cardinality.

Three rules expose the repetition. With them, the existing lift rules compute
the subquery once per order and lift the result:

- `lift_reassociate`: `Lift(x, Lift(q, d, 0), 0) → Lift(Lift(x, q, 0), d, 0)`.
  Repeating x over (d's rows, q's rows) is repeating x over q's rows, then the
  result over d's. The broadcast over the outermost rows moves to the top.
- `lift_common_broadcast`: `Lift(Lift(a, D, 0), Lift(Q, D', 0), z) →
  Lift(Lift(a, Q, z − len(D)), D, 0)`, when D and D' have the same cardinality
  and the outer lift zips all of D's axes. Producer and donor are both repeated over D, so lift a
  onto Q first and repeat the result.
- `aggregate_out_of_lift`, generalized: when an aggregate of `Lift(p, d, z)`
  has an enclosing context K at least as long as d's cardinality, it folds only
  axes of p. So fold p, with context the first `z + len(K) − len(d)` axes of p,
  and lift the result.

On the example, work falls from 467k values to 40k. On the 26 TPC-H and nested
queries, summed over five catalogs, from 132.7M (CSE) to 14.3M, −89% (−90%
from the builder's 140.0M): Q8 315×, Q2 70×, Q7 66×. All results
are the same, and the rules pass per-firing verification (19,071 firings,
none failing). The rule set stays confluent in practice (one normal form under
9 rule orders for all 2423 queries). On generated queries work improves from
−23.4% to −25.1%.

The price is the price of loop-invariant code motion: hoisted work runs for
every inner row, needed or not. Q21 has no qualifying supplier on the first
catalog, so its original plan computes almost nothing there, and the hoisted
plan computes the invariant part for every order: 951 values become 219k on
that catalog. Without statistics a rule cannot know whether the outer rows are
few. A review found the opportunity by hand-rewriting Q8 (84× less work); the
rules recover it without the rewrite.

### 15. Equi-joins and phase ordering

What remains after hoisting is genuine pairwise equality: `lineitem[l_orderkey
= o_orderkey]` inside a projection over `orders` compares every (order, line
item) pair. The experiment `rules_join.py` measures what a join would buy,
without adding one to the LQP:

- `LookupNode(y, key, probe, predicate)`, optimizer-only: for each enclosing
  row, the elements of `y` whose `key` equals `probe` (the enclosing row's key
  value), found by indexing `key` once. It equals `Filter(Lift(y, d, 0),
  predicate)` with `predicate` the equality `key = probe`, and mints the
  alignment that filter mints, so the conditions of finding 3 hold. The
  predicate is a child only for minting; it is never evaluated, but node
  counts include it, and work counts neither the index nor the probing, so
  work understates a lookup's cost.
- `split_key_conjunction`: a filter by `eq and rest`, where `eq` is a key
  equality, is a filter by `eq` followed by a filter by `rest` restricted to
  the rows `eq` keeps.
- `semi_join`: `any(c)`, where a conjunct of `c` is a key equality, is `any` of
  `c` restricted to the rows the equality keeps. The rows it drops have `c`
  false and do not change `any`.
- `lookup_by_key`: a filter, at the first axis of a repeated inner value, by a
  key equality, is a lookup.
- Recognizing a key equality needs an analysis: `peel` unwraps a chain of
  broadcasting lifts, and `strip_axis` decides whether a value is only
  broadcast along an axis and returns it without that axis.

Every result was the same, on five catalogs (and, in a review, on about 95
hand-written queries and 12 further catalogs with empty tables and duplicate
keys). But which joins are found depends on which rules run first. Under
normalize-on-construction, a parent's rule sees its children's normal form.
Two pipelines (work over five catalogs, `spike/workload/phases.py`): the join
rules together with the hoisting rules of finding 14, or the join rules in a
first pass without the hoisting rules, then everything.

| query | builder | join rules with reassociation | join rules first, then reassociation |
| --- | ---: | ---: | ---: |
| Q2 | 1,248,509 | 4,680 | 265,761 |
| Q5 | 5,270,842 | 6,299,160 | 634,030 |
| Q7 | 12,443,074 | 20,648 | 729,270 |
| Q8 | 108,543,990 | 31,475 | 20,155,149 |
| Q10 | 3,874,893 | 2,601,576 | 207,791 |
| Q20 | 4,515,569 | 1,468,230 | 241,918 |
| all 26 | 139,965,409 | 11,024,429 | 22,782,672 |

Taking the better pipeline per query gives 1,655,121 values: 85× less than the
builder's plan, 8.7× less than A2 without join rules (14.3M), and 6.7× and
13.8× less than the two pipelines. The depth-weighted cost (4ⁿ per node at
depth n) chose the first pipeline whenever the costs differed: rightly on 10
queries, wrongly on 7, with 9 exact ties.

Each pipeline loses for a different reason:

- The first pipeline (Q5, Q10, Q20) hoists first, and the join patterns match
  only some of the shapes hoisting produces, so pairwise lifts remain.
- The second (Q2, Q8) finds the lookups, but then no rule moves a
  `LookupNode` out of a lift, so lookups stay at depth 3–5 (Q8 has 2.45M values
  in one lookup).

Both are gaps in rule coverage, found by a review; neither was fixed, so whether
better rules remove the need for a choice is open. This is *phase ordering*:
which rules run first decides which rewrites later rules can see. The standard
answers are complete rules (patterns robust to every shape other rules produce,
and lift rules that also move lookups), or keeping both forms and choosing by
cost, which is what an e-graph does, with a cost that knows a lookup indexes
once.

## Comparison

| | A2 normalizing constructors | A1/A3 sweeps, worklist | B strategies | C e-graph | D Cascades |
| --- | --- | --- | --- | --- | --- |
| Invariant failures | none, with the rule conditions of finding 3 | 1–3% of generated queries | `innermost` none; `outermost` 35% | none | none |
| Copes with the DAG | by construction (hash-consing) | per-node memo | memo per (strategy, node) | natively | natively |
| Cardinality invariants | checked at each construction | checked; transient states fail them | as A2 for `innermost` | need canonical types and invariant-aware extraction | as C |
| Rule ordering / termination | rule list order (irrelevant here: confluent); oriented rules terminate | same, plus sweep order | explicit in the strategy | saturation or a limit | needs budgets |
| Scaling (35k nodes) | linear: 14–19 attempts per node, 0.7 s | A1 linear; A3 quadratic | linear, 3.5 s | superlinear: 21 to 124 attempts per node | budget-bound, then about CSE |
| Explaining a result | trace of firings | trace | trace with bindings | needs proof explanations | merge log |
| Chooses by cost | no | no | no | yes | yes |
| Which rules run first (finding 15) | decided by construction order | decided by sweep order | explicit in the strategy | keeps both forms | keeps both forms, within budget |
| Demand-driven rewrites | need a separate pass | same | a top-down strategy can carry demand | same as A2 | same as A2 |

## Recommendations for the eventual design

1. **Smart constructors that infer types**, used by the builder as well as by
   rewrites. They replace the builder's copying of types from the annotator
   with checks against it.
2. **Hash-consing with structurally minted alignments**, so CSE is free and
   equal filters are one node. This decides how alignments are minted for the
   whole LQP ([Decision 3](#decisions), [Question 1](#open-questions)),
   including the rewrites it rules out (finding 2).
3. **Rules applied in the constructors** (normalize on construction), written as
   plain Python `match` functions, obeying the rule conditions of finding 3. A
   pattern language becomes worth its matcher once rules have to run in a
   second engine; until then a second copy of the rules is a liability.
4. **A separate top-down demand pass** for dead fields.
5. **Land rewrites in order of value and risk:** field shortcut (which also
   removes dead definitions); donor and projection-input simplification; the
   lift rules with totality guards, including the reassociation rules of
   finding 14 (on TPC-H-shaped queries they matter more than everything else
   together); constant folding; then filter pushdown, which needs the
   outer-axis filter ([Question 2](#open-questions)) and the equal-cardinality
   assumption settled ([Question 4](#open-questions)).
6. **Decide how NQL evaluates a correlated equality filter**
   ([Question 7](#open-questions)) next. After hoisting, joins are where the
   cost is: the lookup experiment cuts TPC-H's remaining work 8.7× when the
   better of two pipelines is taken per query, but only 1.3× with one fixed
   pipeline (finding 15).
7. **Make differential testing a standing test** of the optimizer:
   - generated queries, executed on several reshaped catalogs, compared exactly
     (types with catalog alignments fixed);
   - per-firing verification;
   - a regression file;
   - a timeout per optimization.

   The corpus alone would have missed nearly everything this spike found, and
   each review found shapes the generator lacked.
8. **Defer the e-graph** until rewrites have to be chosen by cost. Finding 15
   may be the first such case: hoisting and join recognition rewrite the same
   nodes in conflicting ways. First try to close the rule-coverage gaps it
   names. If a choice remains, the e-graph will need the additions of finding
   8, incremental matching, the join rules written for it, and a cost model
   that can say a lookup indexes once and a filtered axis is smaller.

## Decisions

Decisions the spike made without the owner, numbered for confirmation. Each
says what was undecided, the options, the choice and why, and which results
depend on it.

1. **One prototype branch.** *Undecided:* one branch per approach, or one for
   all. *Options:* per-approach branches; one branch. *Chosen:* one branch,
   `optimizer-prototypes`, holding every engine and the complex workload side
   by side. One harness, one rule set and one query set make the comparison like
   for like, and stacking the shared substrate across branches would have cost
   rebases. *Depends:* nothing measured; branch layout only.
2. **Types are inferred by constructors, not stated by rules.** *Undecided:* how
   a rewrite's new nodes get types. *Options:* rules state output types; rules
   keep the matched node's type; constructors infer types. *Chosen:* infer.
   Rules that change cardinalities (restrict, `filter_true`) would otherwise
   compute types by hand, and inference is checked against the annotator on
   every corpus query. *Depends:* every engine and all results.
3. **Minted alignments are a function of the minting node's structure.** A
   filter or outer filter mints by (predicate node, the input's cardinality up
   to and including the filtered axis). That cardinality always equals the
   predicate's (a node invariant), so in effect a filter's alignment is a
   function of its predicate alone, shared by every input it restricts. A group
   mints by (input node, key node). *Undecided:* how a rewrite's new filters and
   groups get alignments. *Options:* keep the builder's fresh alignment per node
   and rename on CSE; mint by (input, predicate); mint by predicate. *Chosen:* by
   predicate. CSE is then hash-consing, and the restrict rules keep alignments
   without renaming: every field restricted by one predicate shares the
   alignment of the restricted input. Minting by (input, predicate) would give
   each restricted field its own alignment. *Depends:* CSE results; the
   invariant failures of finding 3; the rewrites finding 2 rules out; the
   e-graph's mint-table congruence.
4. **Correct output types may identify minted alignments, never rename catalog
   ones.** *Undecided:* what "same type" means for an optimized plan.
   *Options:* types equal up to renaming (a bijection); any substitution; any
   substitution that maps catalog alignments to themselves. *Chosen:* the last.
   Removing `[true]` merges the filter's minted alignment with its input's. For
   `(students[true].{s: students} | it)[true]` the original type is
   `{s: S @ (A,)} @ (C,)`, with C minted by the outer filter, and the optimized
   one is `{s: S @ (A,)} @ (A,)`. No LQP invariant requires two alignments to
   differ, except that a filter or group mints a fresh one, which the merged
   plan no longer contains. A substitution must be a function, so a rewrite
   that *loses* an equality fails the check (finding 2). Only the root type is
   compared; inner nodes' types are checked by the invariants. *Depends:* every
   "same" count.
5. **The optimizer may remove errors but not add them.** *Undecided:* whether an
   optimized plan may fail less often. *Options:* the same errors exactly;
   remove only; free. *Chosen:* remove only. Field shortcuts and pushdown skip
   evaluation the result does not need. This *changes observable behaviour*:
   `courses.{title, x: 1 / 0}.title` fails as built and succeeds optimized.
   Today's semantics are needed-only in one place (`1 / 0 | 2` succeeds, because
   the pipe's body never reads `it`) and not elsewhere. A query that fails both
   ways may report a different error (finding 5). *Depends:* the totality guards
   (finding 5); the "same" column counts removed errors as same; the "wrong"
   column counts a changed error.
6. **An optimizer-only `OuterFilterNode`** (restrict an outer axis by a
   predicate at a prefix of the cardinality). *Undecided:* how to push a filter
   below a node with deeper fields. *Options:* no pushdown below a projection;
   pushdown by a recursive rewrite of the subgraph; a node that local rules
   push. *Chosen:* the node, because it makes pushdown local and lets the
   e-graph run it. *Depends:* all restrict results.
7. **Rule directions.** *Undecided:* which way each two-way rewrite runs.
   *Options:* for each pair, either direction, or both in an engine that
   tolerates both (the e-graph). *Chosen:* these are the stats-free heuristics
   of finding 7:
   - restrictions move towards the leaves, so fewer elements are computed above
     them;
   - field reads move into lifts, so one field rather than the whole row is
     repeated;
   - operators and total aggregates move out of lifts, so they run once per
     zipped row rather than once per broadcast element.

   Pulling a field access *above* a filter (one filter per column) was dropped:
   it is the inverse of pushing the filter below the access, and the two
   together would not terminate. *Depends:* all rewriting-engine results.
8. **Metrics.** *Undecided:* what "better plan" means without statistics.
   *Options:* node count; work measured on data; a cost formula; execution time.
   *Chosen:* node count (shared nodes once), and work measured by executing on
   the test catalog without scans. Node count is the plan's own size; work shows
   what a rewrite saves on real values. For the corpus and generated queries,
   work is measured on the test catalog only, so the numbers are comparable
   across engines, although 543 generated queries return `[]` there and save
   little. For the complex workload it is summed over every catalog a query ran
   on, because several TPC-H queries are vacuous on the first. Work counts
   every value a lift materializes, which an executor that broadcast lazily
   would not, so it overstates the cost of hoisting (finding 14); it counts
   neither a lookup's index nor its probing, so it understates a lookup's cost
   (finding 15). Execution time
   was not measured: the executor is a reference interpreter. *Depends:* every
   table.
9. **The generated query set and the catalogs.** *Undecided:* how to test beyond
   the corpus. *Options:* a grammar-only generator; a scope-directed one;
   hand-written queries; more catalog data. *Chosen:*
   - scope-directed generation, seed 0;
   - 2000 queries, enough for every engine to run in minutes;
   - at least 8 LQP nodes each, so a query has something to rewrite;
   - 20% of failing queries kept, so error behaviour is tested without
     dominating;
   - predicates that usually read a field, and the shapes each review found
     missing;
   - four reshaped catalogs (seeds 1–4) besides the test catalog;
   - a regression file of hand-written queries.

   *Depends:* every "generated" number and every correctness count.
10. **E-graph costs and budgets.** *Undecided:* how extraction chooses without
    statistics, and when exploration stops. *Options:* tree size; a
    depth-weighted cost; exact DAG-aware extraction; for stopping, saturation or
    a limit. *Chosen:*
    - tree size (egg's default) and depth-weighted with fan-out 4 (a node at
      depth n costs 4ⁿ; a round figure near the test catalog's 2–3 elements per
      list; other values were not tried);
    - saturation limited to 30 iterations and 20k e-nodes (200k on the complex
      workload);
    - Cascades limited to 20k e-nodes, 40k rule applications and 200k pattern
      bindings.

    Exact DAG extraction is NP-hard and was not needed at these sizes.
    *Depends:* C and D results, and Cascades' complex-workload plans.
11. **Equal cardinality is taken to mean equal shape** (finding 6).
    *Undecided:* how a rule tests that two nodes have the same list lengths.
    *Options:* compare cardinalities; prove it from node structure; do not
    rewrite where it matters. *Chosen:* compare cardinalities, because it holds
    for today's nodes and is local. *Depends:* the rules listed in finding 6.
12. **Which operators are total.** *Chosen:*
    - `= != < <= > >= and or`, unary `-` and `not`, and `count sum any all`
      always;
    - `+ - *` when both operands have the same element type (Python ints never
      overflow; float overflow gives `inf`);
    - partial: mixed int/float arithmetic (a huge int raises `OverflowError`),
      `/` and `%` (zero divisor), and `min max avg` (empty input).

    Folding skips any `ArithmeticError`. *Depends:* the lift rules' guards.
13. **Literal identity.** *Chosen:* two literals are the same node when their
    Python type and `repr` agree, so `1`, `1.0`, `true`, `0.0` and `-0.0` are
    distinct, and all NaNs are one. *Depends:* CSE; the `-0.0` and NaN fixes.
14. **What counts as a query error.** *Chosen:* any exception the executor
    raises, compared by kind and message. *Depends:* the error comparisons.
15. **The complex workload.** *Undecided:* generate production-scale queries, or
    translate a public benchmark. *Options:* TPC-H, TPC-DS, the Join Order
    Benchmark, or a generator. *Chosen:* both:
    - TPC-H's 22 business questions, because they are the best-known analytic
      workload and their joins and nesting cover what NQL lacks;
    - a CTE-chain generator, because no benchmark reaches thousands of lines.

    The data is generated here, at toy scale, because the executor is a
    reference interpreter and the catalog must be small enough to run every
    query on five catalogs per engine; TPC's `dbgen` was not needed. The
    queries follow the business questions; the schema, column names and many
    constants are the specification's, and the notes describe them in SQL
    terms, so they are a derived work of TPC-H rather than independent of it.
    TPC's fair-use policy asks that results from a modified, unaudited
    workload be labelled as derived from TPC-H and not compared with published
    TPC-H results. Nothing here is a TPC-H result. The owner should check the
    policy before anything is published. *Depends:* every complex-workload
    result.

## Open questions

1. **Should alignments be minted structurally in the real LQP** (Decision 3),
   with the builder's alignments becoming the constructors'? That changes the
   annotator–builder agreement from identity to renaming, makes every rewrite
   inside a predicate change types above it, and rules out rewrites that rebuild
   a minted node (finding 2) unless nodes can inherit alignments.
2. **Should `FilterNode` restrict an outer axis** (generalizing it to
   `OuterFilterNode`), or should pushdown below projections and lifts not be
   done?
3. **Is "may remove errors" the intended semantics** (Decision 5)? And is the
   error a failing query reports part of its meaning, or may optimization change
   which error is raised?
4. **Equal cardinality ⇒ equal shape:** should it become a stated LQP invariant,
   which means the planned `[0]` slice must mint an alignment, or should
   shape-based rules use another test?
5. **Should optimized plans be what the playground and plan graph show,** or the
   builder's plan, or both? Optimized plans contain shared nodes the builder
   never produces (a hash-consed `Scan` read as row and as whole table) and, with
   pushdown, the new filter kind.
6. **Totality as an operator property:** a flag on `BinaryOp`/`AggregateOp`, or a
   separate table in the optimizer?
7. **How should a correlated equality filter be evaluated?** NQL writes joins as
   `inner[k = outer_k]` inside a projection over the outer table, which today
   lifts the whole inner table to every outer row. After the hoisting of
   finding 14, that is the largest remaining cost on TPC-H-shaped queries. A
   node that indexes the inner table once (finding 15's `LookupNode`, or a join
   node) would let a rule replace the pairwise comparison. Is that a language
   question (relationships, `.rel`), an LQP one, or both?

## Leftover ideas

- **Lift rules for `LookupNode`** (moving a lookup out of a lift, as the lift
  rules move operators) and **join patterns robust to every hoisted shape**:
  the two rule-coverage gaps of finding 15. The first rebuilds a minted node
  from different inputs (a lookup over the unlifted probe), which finding 3's
  second condition forbids under structural minting; like filter through
  group, it needs alignment inheritance.
- **Join rules in the e-graph**, with a cost that knows a lookup indexes once,
  to resolve finding 15 by choice instead of by pipeline.
- **Hoisting only where outer rows exist:** guard finding 14's rules, or make
  lifts lazy in the executor, so that hoisting cannot make Q21-like queries
  slower.
- **Alignment inheritance**, so that filter-through-group, inner restrictions
  and lookups moved out of lifts can keep the alignment of the node they
  rebuild. Three of the rewrites this spike wanted are blocked on it; it is the
  most valuable change to structural minting ([Question 1](#open-questions)).
- **Row-independent predicates.** `Filter(x, Lift(b, x, 0))` keeps all or nothing.
  It cannot be expressed without a conditional node.
- **Incremental e-matching** (egg's) and an exact DAG extraction (ILP), to tell
  whether the e-graph's cost here is inherent.
- **Proof explanations** for the e-graph (egg's), to make it debuggable.
- **Critical-pair analysis of the rule set**, to check confluence statically.
- **Generating rule tests from patterns:** instantiate a rule's left-hand side
  with random typed sub-plans, a targeted complement to `verify_rules.py`.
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
uv run python -m spike.workload.check     # the TPC-H queries plan and run
uv run python -m spike.workload.tpch_work # TPC-H work per query, with and without reassociation
uv run python -m spike.workload.phases    # join rules and phase ordering
uv run python -m spike.workload.scale out.jsonl   # the complex workload, every engine
uv run python -m spike.explain 'courses[count(students) > 2].{title}'
uv run python -m spike.gen 2000 > spike/generated.txt   # regenerate the query set
```
