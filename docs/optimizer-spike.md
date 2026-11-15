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
  strategies failed on 1–34% of generated queries.
- **Inconsistent plans fail invariants; wrong values need differential
  testing.** Every inconsistent intermediate plan failed an invariant during
  construction. Bugs that got past the invariants were found by the harness,
  by hand-written queries and by reading the code: `-0.0` merged with `0.0`, an
  unsound case in a rule, lost or renamed alignments. After the fixes, no
  engine returns a wrong value on the 2423 test queries, 28 regression queries
  and 54 complex-workload queries; that is the claim, not more.
- **Measured effect** (normalizing constructors), as nodes / work (values the
  executor computes, scans excluded):

  | workload | nodes | work |
  | --- | ---: | ---: |
  | corpus | −15% | −26% |
  | generated | −19% | −23% |
  | TPC-H | +1% | −4% |
  | CTE chains | more than −99% | — |

  CTE-chain plans collapse to the few views the final selection reads.
  TPC-H's cost sits in joins, which NQL writes as correlated filters (nested
  loops) and no rule here touches.
- **Scaling** (CTE chains up to 35k LQP nodes): normalizing constructors grow
  linearly, about 12 rule attempts per node and 0.9 s at 35k nodes. The
  worklist driver grows quadratically (146 s at 8.7k nodes). Saturation grows
  faster than linearly (174 s and a million rule attempts at 8.7k). Cascades
  hit its budget from 2.6k lines on and then barely optimized.
- **Recommendation:** start with smart constructors, hash-consing with
  structurally minted alignments, and rules applied in the constructors,
  written as Python `match` functions, plus a separate top-down pass for
  demand. The next big win is not in the optimizer's architecture but in a
  rewrite this rule set lacks: turning a correlated equality filter into a
  join. That needs an LQP node NQL does not have yet. Keep the e-graph in
  reserve until a rewrite has to be chosen by cost.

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
| lift | `field_into_lift`, `binary_out_of_lift`, `unary_out_of_lift`, `aggregate_out_of_lift`, `lift_of_lift`, donor and projection-input simplification, `identity_projection` | Compute before broadcasting: `Binary(Lift(a, d), Lift(b, d)) → Lift(Binary(a, b), d)`, `count(Lift(students, courses)) → Lift(count(students), courses)`. Read a field before broadcasting. Fuse a lift of a lift. A lift reads only its donor's shape and a table projection only its input's, so either can be replaced by a smaller node of the same shape. |
| restrict | `restrict_down` (7 cases), `filter_true` | Push a restriction towards the leaves; drop `[true]`. |

Two further rules are *not* in the default set, for reasons in finding 2:

- restricting through a filter or group of a deeper axis (`restrict_inner`);
- filter through group (`rules_extra.py`, finding 13).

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
- `regressions.txt` holds every query that exposed a bug in this spike (28);
  `run_regressions.py` runs every engine on it.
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
| CSE only (hash-consing) | 423 | 0 | 0 | −2.0% | −0.7% | 0.07 |
| A1 bottom-up sweeps | 423 | 0 | 0 | −15.1% | −26.4% | 0.16 |
| A2 normalizing constructors | 423 | 0 | 0 | −15.1% | −26.4% | 0.12 |
| A3 worklist + rebuild above | 423 | 0 | 0 | −15.0% | −26.4% | 0.15 |
| B innermost | 423 | 0 | 0 | −15.1% | −26.4% | 0.33 |
| B fixpoint(bottom_up) | 423 | 0 | 0 | −15.1% | −26.4% | 0.31 |
| B outermost | 407 | 16 | 0 | −15.2% | −25.3% | 0.30 |
| C e-graph, tree size | 423 | 0 | 0 | −15.5% | −8.8% | 0.49 |
| C e-graph, depth-weighted | 423 | 0 | 0 | −15.4% | −26.1% | 0.55 |
| D Cascades, depth-weighted | 423 | 0 | 0 | −15.3% | −26.1% | 0.45 |

### Generated (2000 queries)

| engine | same | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 2000 | 0 | 0 | −4.0% | −1.3% | 0.18 |
| A1 bottom-up sweeps | 1937 | 62 | 1 | −18.4% | −23.0% | 0.69 |
| A2 normalizing constructors | 1999 | 0 | 1 | −19.0% | −23.4% | 0.51 |
| A3 worklist + rebuild above | 1982 | 17 | 1 | −18.8% | −23.3% | 1.16 |
| B innermost | 1999 | 0 | 1 | −19.0% | −23.4% | 1.55 |
| B fixpoint(bottom_up) | 1937 | 62 | 1 | −18.3% | −23.0% | 1.25 |
| B outermost | 1312 | 687 | 1 | −18.9% | −23.2% | 1.16 |
| C e-graph, tree size | 1999 | 0 | 1 | −20.1% | −19.3% | 2.72 |
| C e-graph, depth-weighted | 1999 | 0 | 1 | −19.5% | −22.1% | 3.14 |
| D Cascades, depth-weighted | 1999 | 0 | 1 | −19.5% | −22.1% | 1.84 |

Without `filter_true`, the one default rule that removes a minted alignment, A1
and A3 pass all 2000 generated queries.

### Which rules matter (A2)

Each row includes hash-consing.

| rules | corpus nodes | corpus work | generated nodes | generated work |
| --- | ---: | ---: | ---: | ---: |
| all | −15.1% | −26.4% | −19.0% | −23.4% |
| without shortcut | −10.1% | −20.4% | −6.8% | −8.2% |
| only shortcut | −7.4% | −5.5% | −10.8% | −9.9% |
| without fold | −9.8% | −25.8% | −14.7% | −22.4% |
| only fold | −6.7% | −1.2% | −5.7% | −1.5% |
| without lift | −12.4% | −6.0% | −9.4% | −8.8% |
| only lift | −5.8% | −19.9% | −5.8% | −8.7% |
| without restrict | −15.2% | −26.3% | −17.3% | −19.8% |
| only restrict | −1.6% | −0.6% | +0.7% | +1.8% |

The families depend on each other. Restrict alone makes generated plans
*bigger*: a pushed filter becomes one restriction per field, until the shortcut
removes the projection. With the other families, restrict gains 2 points of
nodes and 4 of work.

Most frequent firings on generated queries:

| rule | firings |
| --- | ---: |
| `restrict_down` | 1787 |
| `field_of_projection` | 1425 |
| `simplify_donor` | 1101 |
| `simplify_projection_input` | 903 |
| `field_into_lift` | 653 |
| `binary_out_of_lift` | 651 |

Every generated query saturated in the e-graph, at most 151 e-nodes.

## Complex workload

The owner asked for complex and very complex queries, up to production scale.
The workload (`spike/workload/`) has four parts:

- **A TPC-H-shaped catalog** (`tpch.py`): region, nation, supplier, customer,
  part, partsupp, orders, lineitem, with TPC-H's column names, at toy scale (87
  line items), and four further catalogs from other seeds. Data is generated
  here, not taken from TPC's `dbgen`. Dates are ints `yyyymmdd`. Plus
  `customer_orders`: the same customers with their orders nested, each order
  with its line items nested.
- **The 22 TPC-H business questions in NQL** (`tpch_queries.py`), written from
  the questions, not translated from the specification's SQL text, with
  constants adapted to the data ([Decision 15](#decisions)). 4–23 lines and
  22–149 LQP nodes each.
- **Four queries over the nested catalog,** the shape SQL needs joins and
  `GROUP BY` for and NQL reaches by paths.
- **Generated CTE chains** (`big.py`). Long production SQL is mostly a chain of
  CTEs. The NQL form is a struct literal whose items are views (an item reads
  earlier items by name, as a CTE does), followed by a projection selecting five
  of them. Views are filters, projections with computed and correlated columns,
  groups, semi-joins and scalar aggregates. Sizes run from 10 to 3200
  definitions: 35 to 10,500 lines, 124 to 35,000 LQP nodes. Unselected views are
  dead, as unused CTEs are in real workloads.
- **A dashboard:** all 26 TPC-H and nested queries as fields of one struct (245
  lines, 1438 nodes).

All 54 queries give the same results under every engine that ran on them
(`scale.py`; the TPC-H queries on five catalogs, generated queries on two).

### What NQL could not express

Every TPC-H question could be written, but with these gaps (language feedback,
not changes):

| Gap | Questions | Workaround |
| --- | --- | --- |
| No join operator | all multi-table ones | A correlated filter, `lineitem[l_orderkey = o_orderkey]` inside a projection over `orders`: a nested loop. Q8 computes 20 million values over 87 line items. |
| No single-row slice (`[0]`) for a scalar subquery | Q2, Q7, Q8, Q9, Q10, Q18 | A number: `sum` over the one-element list. A text value stays a list, so it cannot be a group key (Q7 becomes two groups, Q9 groups by the nation key). |
| No `ORDER BY` / `LIMIT` | Q1–Q3, Q10, Q18, Q21 and others | Dropped. |
| No `LIKE` / `SUBSTRING` | Q2, Q9, Q13, Q14, Q16, Q20, Q22 | The catalog has a separate column to compare (`p_color`, `c_phone_prefix`), or an `or` chain. |
| No `CASE` | Q8, Q12, Q14 | A filter inside the aggregate: `sum(value[brazil].volume)`. |
| No `COUNT(DISTINCT …)`, no flatten | Q16 | Count the suppliers that occur in the group's nested lists. |
| No table aliases | Q17, Q21 (self-joins) | Rename the outer columns with a projection first; otherwise the inner table's input frame shadows them. |
| A sibling named like a field shadows the field for later siblings | N1 | Rename the sibling. |
| `avg` / `min` / `max` fail on an empty list | Q2 | Filter on `count(...) > 0` first. |
| No dates or intervals | Q1, Q3–Q8, Q10, Q12, Q14, Q15, Q20 | Ints `yyyymmdd`; `EXTRACT(YEAR)` is `/ 10000`; intervals are literal bounds. |
| `EXISTS`, `IN` | many | `any(t.(cond))`, `not any(...)`, `or` chains: expressible, not a gap. |

### How the engines scale

CTE chains, averages over three seeds per size (`—`: not run, after the engine
exceeded 120 s on a smaller size):

| defs | lines | nodes | CSE | A1 | A2 | A2 + prune | A3 | B innermost | C e-graph | D Cascades |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 35 | 124 | 0.00 s | 0.01 s | 0.00 s | 0.00 s | 0.03 s | 0.01 s | 0.02 s | 0.01 s |
| 50 | 162 | 542 | 0.00 s | 0.01 s | 0.01 s | 0.01 s | 0.53 s | 0.04 s | 0.23 s | 0.07 s |
| 200 | 644 | 2111 | 0.04 s | 0.06 s | 0.04 s | 0.05 s | 9.5 s | 0.15 s | 2.8 s | 0.36 s |
| 400 | 1286 | 4288 | 0.04 s | 0.09 s | 0.07 s | 0.09 s | 35 s | 0.33 s | 13 s | 0.99 s |
| 800 | 2611 | 8745 | 0.09 s | 0.18 s | 0.17 s | 0.29 s | 146 s | 0.76 s | 174 s | 1.9 s |
| 1600 | 5267 | 17565 | 0.27 s | 0.56 s | 0.65 s | 0.30 s | — | 1.7 s | — | 2.7 s |
| 3200 | 10500 | 35173 | 0.62 s | 1.5 s | 0.89 s | 1.0 s | — | 3.2 s | — | 3.5 s |

Rule attempts, and e-graph or memo size:

| defs | nodes before | A2 attempts | A2 nodes after | e-graph attempts | e-graph e-nodes | Cascades applications | Cascades nodes after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 50 | 542 | 7.9k | 130 | 20k | 845 | 3.6k | 123 |
| 200 | 2111 | 31k | 157 | 121k | 3.4k | 15k | 151 |
| 800 | 8745 | 117k | 147 | 993k | 23k | 40k (budget) | 5669 |
| 3200 | 35173 | 425k | 238 | — | — | budget | 22226 |

- Normalizing constructors are linear: about 12 rule attempts per node, at any
  size.
- The worklist driver is quadratic, because each rewrite rebuilds everything
  above it.
- Saturation is superlinear: naive re-matching of every class every iteration,
  and an e-graph that grows to 2.6 e-nodes per original node.
- Cascades is fast until its budget, then useless: at 800 definitions and above
  it stopped before reaching the selection, and its plans kept most dead views.

On these chains every engine that finishes produces 130–240 nodes from up to
35,000: the final projection reads five views, the field shortcut replaces the
access by the view's node, and everything else is unreachable. CTE-heavy
queries are dominated by dead-view elimination, which falls out of the shortcut
rule and DAG reachability, with no separate pass.

### Which rewrites matter on the complex workload

| workload | engine | nodes | work |
| --- | --- | ---: | ---: |
| TPC-H (22) | A2 | +1.1% | −4.0% |
| TPC-H (22) | e-graph | −2.0% | −4.0% |
| nested (4) | A2 | −4.5% | +2.0% |
| nested (4) | e-graph | −11.6% | −11.6% |
| dashboard | A2 | −17.0% | −4.3% |
| dashboard | e-graph | −20.6% | −4.3% |

Per TPC-H query (A2):

- most queries change by less than 5% in work;
- Q7 −35%: the shared `window` view and its lifts are computed once;
- Q1 −15%; Q19 −7%; Q4 −8%;
- Q21 +54%: filter pushdown restricts each column of a renamed self-join
  separately, filtering three columns where the original filtered one row;
- Q8, the most expensive query (20 million values), is unchanged.

What dominates TPC-H is joins written as correlated filters. A correlated
filter inside a projection is evaluated over a lift of the whole inner table to
every outer row (`Lift(lineitem, orders, 0)`), and the equality predicate is
computed for every pair. No rule here changes that: the lift rules move
computation out of lifts, but the predicate reads both sides, so it cannot
move. The rewrite that would help, recognizing `inner[k = outer_k]` as an
equi-join and evaluating it by grouping or indexing the inner table once, needs
a node the LQP does not have. That is a question about the LQP, not the
optimizer ([Question 7](#open-questions)).

The dashboard gains 17–21% in nodes from CSE across queries (shared scans,
lifts and views), but its work barely moves, for the same reason.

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
then gained. Per-firing verification (`verify_rules.py`: 17586 firings, both
rule sets, five catalogs, none failing) names the guilty rule. A planted bug,
dropping the totality guard of `aggregate_out_of_lift`, was caught at 33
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
Tree-size extraction therefore loses most of the work saving (−8.8% vs −26.4%
on the corpus). The depth-weighted cost recovers most of it. It assumes every
axis has a constant fan-out, and filter pushdown would need a second assumption
(a filtered axis is smaller) to be chosen at all. With tree size the e-graph
actually undoes a pushdown (finding 11).

For the rewrites tried here, the e-graph found slightly smaller plans: on
generated queries, tree size −20.1% nodes and depth-weighted −19.5%, against
A2's −19.0%. Both saved less work (−19.3% and −22.1% against −23.4%). On the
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
e-graph on the generated set, with fewer rule attempts and in less time (1.8 vs
3.1 ms per query). Counted the same way, one attempt per rule whose root kind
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
  root.** The plans it then extracts are nearly unoptimized: 22k of 35k nodes
  kept, against A2's 238.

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
- The e-graph's plan differs from A2's on 17% (depth-weighted) to 32% (tree size)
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

Normalize, prune, normalize: generated −20.4% nodes, −25.4% work, against −19.0%
and −23.4% without the pass. The corpus barely changes (2 fields). An optimizer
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

## Comparison

| | A2 normalizing constructors | A1/A3 sweeps, worklist | B strategies | C e-graph | D Cascades |
| --- | --- | --- | --- | --- | --- |
| Invariant failures | none, with the rule conditions of finding 3 | 1–3% of generated queries | `innermost` none; `outermost` 34% | none | none |
| Copes with the DAG | by construction (hash-consing) | per-node memo | memo per (strategy, node) | natively | natively |
| Cardinality invariants | checked at each construction | checked; transient states fail them | as A2 for `innermost` | need canonical types and invariant-aware extraction | as C |
| Rule ordering / termination | rule list order (irrelevant here: confluent); oriented rules terminate | same, plus sweep order | explicit in the strategy | saturation or a limit | needs budgets |
| Scaling (35k nodes) | linear, 0.9 s | A3 quadratic | linear, 3.2 s | superlinear | budget-bound |
| Explaining a result | trace of firings | trace | trace with bindings | needs proof explanations | merge log |
| Chooses by cost | no | no | no | yes | yes |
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
   removes dead views); donor and projection-input simplification; constant
   folding; lift rules with totality guards; then filter pushdown, which needs
   the outer-axis filter ([Question 2](#open-questions)) and the
   equal-cardinality assumption settled ([Question 4](#open-questions)).
6. **Decide how NQL evaluates a correlated equality filter**
   ([Question 7](#open-questions)) before investing in more rewrites. On
   TPC-H-shaped queries that is where the cost is, and no rule here can reach
   it.
7. **Make differential testing a standing test** of the optimizer:
   - generated queries, executed on several reshaped catalogs, compared exactly
     (types with catalog alignments fixed);
   - per-firing verification;
   - a regression file;
   - a timeout per optimization.

   The corpus alone would have missed nearly everything this spike found, and
   each review found shapes the generator lacked.
8. **Defer the e-graph** until a rewrite has to be chosen by cost (pushing a
   filter or not, the order of relationship traversals). By then it will need
   the additions of finding 8, incremental matching, and a cost model that can
   say a filtered axis is smaller.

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
   what a rewrite saves on real values. Work is measured on one catalog only, so
   the numbers are comparable across engines, although 543 generated queries
   return `[]` there and save little. Execution time was not measured: the
   executor is a reference interpreter. *Depends:* every table.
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

    The queries are written from the published business questions, not copied
    from the specification's SQL text. The data is generated here, not by TPC's
    `dbgen`, because the TPC end-user licence covers its tools and
    specification text. This is the spike's reading of the licence, which the
    owner should confirm before anything is published. *Depends:* every
    complex-workload result.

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
   lifts the whole inner table to every outer row. A join, lookup or group-index
   node in the LQP would let a rule turn that into a single pass. It is the
   largest remaining cost on TPC-H-shaped queries; is that a language question
   (relationships, `.rel`) or an LQP one?

## Leftover ideas

- **Equi-join recognition** (Question 7): find `Filter(Lift(inner, outer, z),
  BinaryExpr(=, FieldAccess(…, k), Lift(outer_k …)))` and replace it by a node
  that groups the inner table by `k` once.
- **Alignment inheritance**, so that filter-through-group and inner restrictions
  can keep the alignment of the node they rebuild.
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
uv run python -m spike.workload.scale out.jsonl   # the complex workload, every engine
uv run python -m spike.explain 'courses[count(students) > 2].{title}'
uv run python -m spike.gen 2000 > spike/generated.txt   # regenerate the query set
```
