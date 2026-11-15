# Optimizer spike: a logical optimizer for the LQP

A spike, not a design: it answers questions with measured results, and its
code (branch `optimizer-prototypes`) is not meant to merge. The question is
how an optimizer for the LQP should be built, not which rewrites it should
do: how plans are matched, how rewrites are expressed and applied, how rules
are selected and ordered, how termination and confluence are handled, and how
correctness is checked. The optimizer is *logical*: no statistics, no row
counts, no cost model based on data sizes.

Six engines were built over one shared substrate and one rule set, and run
on the query corpus and on 2000 generated queries. The [Decisions](#decisions)
the spike made on its own are listed at the end, numbered, for the owner to
confirm; [Open questions](#open-questions) are separate.

## Summary

- **Types should be derived, not stated.** Every LQP node's `output_type` is a
  function of its kind, its parameters, its children's types and the
  alignments a filter or group mints. Smart constructors that infer it
  reproduce the annotator's type for all 423 corpus queries. With them a
  rewrite never writes a type, and every rewrite is checked by the node
  invariants on construction.
- **Minted alignments behave like bound variables.** If a filter mints its
  alignment from its structure (its predicate and the cardinality it filters),
  common-subexpression elimination is plain hash-consing, and pushing a filter
  through a projection keeps every alignment unchanged. The price is that a
  rewrite anywhere inside a predicate changes the alignment of the filter and
  so the type of every node above it.
- **That makes most rewrite drivers unsound on this IR.** Nodes that read one
  filter are tied together by its alignment, so a rewrite has to apply to a DAG
  node and everything above it at once, never to one path through the DAG. Of
  the drivers tried, only *normalizing constructors* (each node rewritten to
  normal form when it is built, before any parent sees it), Stratego's
  `innermost`, the e-graph and the Cascades memo were sound with every rule. The
  others crashed on up to 46% of generated queries.
- **No engine ever returned a wrong result.** Every unsound intermediate plan
  failed a node invariant on construction. Differential testing against
  generated queries found every bug; the corpus alone found one class of them.
- **Measured effect** (best sound engine, generated queries): −27% nodes, −27%
  work (values the executor produces). Hash-consing alone: −6% / −3%. Field
  shortcuts and lift rewrites carry most of it; pushing filters to the leaves
  adds 7 points of work on generated queries and almost nothing on the corpus.
- **Recommendation:** start with smart constructors, hash-consing with
  structurally minted alignments, and rules applied in the constructors. Write
  rules as Python `match` functions or in a small pattern language; both work.
  Keep the e-graph in reserve for when a rewrite has to choose between
  alternatives by cost; it costs about 8× more per query here and gained nothing
  over oriented rules.

## Setup

### Shared substrate (`nql/optimizer/core.py`)

- **Generic view.** `children(node)`, `params(node)` and `kind(node)` let an
  engine match and rebuild nodes without a case per kind.
- **Smart constructors with type inference (`Interner`).** `mk.lift(p, d, z)`,
  `mk.field_access(x, f)`, `mk.filter(x, pred)` and the rest compute
  `output_type` from their arguments. `mk.rebuild(node, new_children)`
  re-infers. A `GroupByNode`'s type is inferable too: `value` keeps the input
  fields whose names the key does not use. Importing a builder plan through the
  constructors reproduces every corpus type up to renaming of alignments.
- **Hash-consing.** With sharing on, a node structurally equal to an existing
  one *is* that node. Filters and groups mint their alignments from their
  structural key (see [Decision 3](#decisions)), so two equal filters are one
  node with one alignment.
- **`OuterFilterNode(input, predicate)`**, an optimizer-only node: a filter of
  an *outer* axis of a deeper value, where the predicate is at a prefix of the
  input's cardinality. A `FilterNode` is the case where the predicate is at the
  input's whole cardinality. It is executable (the spike's `OptExecutor` runs
  it) and is what makes filter pushdown local (below).

### The rule set

The same rules, written once as Python functions (`rules_py.py`) and once in
the pattern language (`rules_dsl.py`, 28 rules):

| Family | Rules | What it does |
| --- | --- | --- |
| shortcut | `field_of_projection` | `FieldAccess(Projection{…, f: x, …}, f) → x`: the static field-access shortcut `docs/lqp.md` defers. Holds for table projections too: the column *is* the field's node. |
| fold | `fold_binary`, `fold_unary` | Evaluate operators on literals; skip a fold that raises (`1 / 0`). |
| lift | `field_into_lift`, `binary_out_of_lift`, `unary_out_of_lift`, `aggregate_out_of_lift`, `lift_of_lift`, donor and projection-input simplification, `identity_projection` | Compute before broadcasting: `Binary(Lift(a, d), Lift(b, d)) → Lift(Binary(a, b), d)`, `count(Lift(students, courses)) → Lift(count(students), courses)`. Read a field before broadcasting. Fuse a lift of a lift. A lift reads only its donor's *shape* and a table projection only its input's, so either can be replaced by a smaller node of the same shape. |
| restrict | 9 `restrict_*` cases, `filter_true` | Push a filter (of any axis) towards the leaves; drop `[true]`. |

Filter pushdown needs no rewriting of the predicate. In the single-tier LQP the
predicate is just a bool value at the filtered cardinality, wherever it was
computed from. Filtering a projection is filtering each of its fields and its
input by that same predicate:

```text
Filter(Projection{f1: x1, f2: x2} from in, pred)
  → Projection{f1: OuterFilter(x1, pred), f2: OuterFilter(x2, pred)} from Filter(in, pred)
```

Each `OuterFilter` then moves down independently, through a binary operator
(filter both operands), a field access (filter the producer), a lift (filter the
producer at a zipped axis, the donor at a broadcast one), an aggregate (filter
the operand at an outer axis), until it reaches a node at the predicate's
cardinality, where it becomes a plain `FilterNode`. This is the explicit-
substitution trick of the λσ-calculus: a global operation, *restrict this
subgraph to these rows*, becomes a node that local rules push through. Because
the filter is now a node, it also works in the e-graph, where a recursive
rewrite of a subgraph would have to pick one of many alternatives.

Which axis a rule applies to is decided by cardinality arithmetic, not by node
identity. With hash-consing, `courses.{nested: courses}` reads one `Scan(courses)`
node twice: as the row (zipped) and as the whole table (broadcast). Restricting
the row must filter the donor of `Lift(Scan(courses), Scan(courses), 0)`, not
its producer. Substituting the node `courses` by its filtered version wherever
it appears would filter both.

### Harness (`spike/`)

- `harness.py` plans a query, optimizes it, executes both plans and compares:
  results exactly (`strict_equal`: `1`, `1.0` and `true` differ, lists and
  struct fields in order), output types up to a substitution of alignments
  ([Decision 4](#decisions)), errors ([Decision 5](#decisions)).
- `gen.py` generates queries over the test catalog. It is scope-directed: it
  tracks the input frames and the fields in them, so names usually resolve.
  It keeps queries that annotate and have at least 8 LQP nodes; most queries
  that fail at execution are dropped, 20% kept to test that the optimizer adds
  no error. About half of the attempts annotate. A grammar-only first version
  accepted 0.1% and rarely referenced row fields; it found nothing.
  `generated.txt` is 2000 queries, seed 0.
- Metrics: LQP node count (each shared node once), and *work*: every list
  element and scalar of every node's result, each node evaluated once. Work is
  measured on the test catalog; it is a measurement, not a cost model.
- `verify_rules.py` checks each rule firing on its own: the matched node and its
  replacement evaluate to the same value.

## The engines

**A1, bottom-up sweeps** (`passes.py`). Rebuild the DAG from the leaves once per
round; at each node apply rules until none fires; repeat until the root is
unchanged. Optionally one rule group per pass.

**A2, normalizing constructors** (`passes.py`). The rules run inside the smart
constructors: building a node returns its normal form. The node's children were
normalized when they were built, and a rule's replacement is built through the
same constructors, so it is normal too. Optimizing a plan is importing it.
Together with hash-consing this is what Filliâtre and Conchon describe for
hash-consed terms, and what peephole folders in IR builders do.

**A3, worklist with replace-all-uses** (`passes.py`), shaped like MLIR's greedy
driver. Pop a node; if a rule rewrites it, rebuild every node above it (the
nodes are immutable, so this stands in for in-place replace-all-uses) and push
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

Rules do not know their engine: matching reads terms through an `Access` (one
alternative for a DAG node, one per e-node for an e-class), and templates build
through a constructor API that both the interner and the e-graph implement.
Strategies are Stratego's combinators (`Seq`, `Choice`, `Try`, `Repeat`, `All`,
`One`, `bottom_up`, `top_down`, `innermost`, `outermost`), memoized per
(strategy, node) so a shared node is rewritten once.

**C, e-graph with equality saturation** (`egraph.py`), egg-style. E-classes in a
union-find, a hashcons, congruence closure on rebuild, the `rules_dsl` rules
e-matched. The class analysis is the type. A merge asserts two values are equal,
so it *unifies their types*: a second union-find over alignments.
`Filter(x, true) = x` identifies the filter's alignment with x's. Minted
alignments are a function of their key, so when merges make two keys equal, what
they minted is unified as well: congruence closure for alignments. Extraction
picks one e-node per class by cost and builds LQP nodes with the class's
canonical type. An e-node whose node would break an invariant under that type,
such as a filter whose minted alignment has been identified with its input's, is
not extractable; its class always has an alternative. Two costs: tree size, and
*depth-weighted* (a node at a cardinality of depth n costs 4ⁿ: every axis
assumed to hold 4 elements per list).

**D, Cascades-style memo** (`cascades.py`), on the e-graph's data structure.
Exploration is top-down and on demand (a child group is explored only when a
rule's pattern looks into it), each rule is applied at most once per group
expression, and there is no congruence closure after merges.

## Results

Every query in `python/tests/queries.py` (423 distinct) and the 2000 generated
queries, optimized and executed. *Same result* includes queries whose original
plan fails and whose optimized plan fails or succeeds ([Decision 5](#decisions)).
*Wrong* counts different values, different types or added errors. Node and work
changes are over the queries that did not crash. Times are the optimizer's own,
in CPython, on this container: indicative only.

### Corpus (423 queries)

| engine | same result | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 423 | 0 | 0 | −2.0% | −2.3% | 0.06 |
| A1 bottom-up sweeps | 423 | 0 | 0 | −15.1% | −20.8% | 0.13 |
| A2 normalizing constructors | 423 | 0 | 0 | −15.1% | −20.8% | 0.12 |
| A3 worklist + rebuild above | 423 | 0 | 0 | −15.0% | −20.8% | 0.11 |
| B innermost | 423 | 0 | 0 | −15.1% | −20.8% | 0.33 |
| B fixpoint(bottom_up) | 423 | 0 | 0 | −15.1% | −20.8% | 0.40 |
| B outermost | 407 | 16 | 0 | −15.2% | −19.8% | 0.31 |
| C e-graph, tree size | 423 | 0 | 0 | −15.5% | −8.1% | 0.51 |
| C e-graph, depth-weighted | 423 | 0 | 0 | −15.4% | −20.6% | 0.92 |
| D Cascades, depth-weighted | 423 | 0 | 0 | −15.3% | −20.6% | 0.46 |

### Generated (2000 queries)

| engine | same result | crash | wrong | nodes | work | ms/query |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CSE only (hash-consing) | 2000 | 0 | 0 | −6.4% | −3.4% | 0.30 |
| A1 bottom-up sweeps | 1904 | 96 | 0 | −26.4% | −26.5% | 1.00 |
| A2 normalizing constructors | 2000 | 0 | 0 | −27.1% | −26.9% | 0.36 |
| A3 worklist + rebuild above | 1974 | 26 | 0 | −26.7% | −26.6% | 0.91 |
| B innermost | 2000 | 0 | 0 | −27.1% | −26.9% | 1.71 |
| B fixpoint(bottom_up) | 1886 | 114 | 0 | −26.1% | −26.3% | 1.13 |
| B outermost | 1071 | 929 | 0 | −24.1% | −24.6% | 1.03 |
| C e-graph, tree size | 2000 | 0 | 0 | −27.8% | −22.6% | 3.56 |
| C e-graph, depth-weighted | 2000 | 0 | 0 | −27.3% | −25.4% | 2.88 |
| D Cascades, depth-weighted | 2000 | 0 | 0 | −27.2% | −25.4% | 2.53 |

Without the one rule that removes a minted alignment (`filter_true`), A1 and A3
pass all 2000 generated queries (−20.6% nodes, −21.2% work).

### Which rules matter (A2)

Each row includes hash-consing.

| rules | corpus nodes | corpus work | generated nodes | generated work |
| --- | ---: | ---: | ---: | ---: |
| all | −15.1% | −20.8% | −27.1% | −26.9% |
| without shortcut | −10.1% | −16.5% | −19.6% | −18.2% |
| only shortcut | −7.4% | −5.8% | −9.7% | −7.7% |
| without fold | −9.8% | −20.4% | −19.5% | −25.2% |
| only fold | −6.7% | −2.7% | −8.1% | −3.6% |
| without lift | −12.4% | −6.2% | −11.8% | −10.4% |
| only lift | −5.8% | −16.1% | −9.9% | −12.4% |
| without restrict | −15.2% | −20.7% | −20.0% | −19.6% |
| only restrict | −1.6% | −2.2% | −5.3% | −5.0% |

Most frequent firings on the generated set: `restrict_down` 1738,
`simplify_donor` 1250, `binary_out_of_lift` 1016, `fold_binary` 949,
`field_of_projection` 847, `filter_true` 775. Saturation stayed small: at most
101 e-nodes for any generated query, and every query saturated.

## Findings

### 1. Types are a derived analysis; let constructors compute them

Every node's type follows from its children and parameters, plus minted
alignments. The builder already computes these types, from the annotator; the
optimizer needs the same computation from the node's own inputs, because a
rewrite produces nodes the annotator never saw. With inference in the
constructors, a rule says what to build, never what type it has. The
`__post_init__` invariants then check every rewrite as it happens. A type that
changes below a node (a filter now mints a different alignment) reaches every
node above it, because rebuilding infers the type afresh.

### 2. Minted alignments are bound variables

A filter or group mints a fresh alignment, and every node computed from its rows
carries that alignment in its cardinality. That is the role of a bound variable:
the filter binds it, and nodes above the filter refer to it. Two consequences:

- **Equality is up to renaming.** Two builder filters with the same input and
  predicate are equal values with different alignments, so CSE has to rename
  one alignment to the other in every node above. If the alignment is instead a
  function of the filter's structure (its predicate and the cardinality it
  filters, [Decision 3](#decisions)), equal filters mint the same alignment and
  CSE is plain hash-consing. This is the hash-consing analogue of de Bruijn
  indices.
- **Some rewrites change a bound alignment.** `Filter(x, true) → x` replaces the
  filter's alignment with x's. With structural minting so does *any* rewrite
  inside a predicate, because the predicate is part of the key. Every node above
  then has a new type.

The keys were chosen so that the restrict rules keep alignments unchanged.
Every value restricted by one predicate at one axis gets one alignment, so the
projection's fields and input in the pushdown above agree without further work.

### 3. Rewrites apply to DAG nodes, never to paths

In a tree, rewriting one occurrence of a subterm is legitimate. In the LQP,
occurrences of a node are tied together by the alignments in their types.
`courses[p].{title}` reads the filter twice, through `FieldAccess(filter,
"title")` and as the projection's input. A strategy that rewrites inside `p`
along one path (Stratego's `one`, and `outermost`, which is built from it)
rebuilds the field access with the filter's new alignment and leaves the
projection's input with the old one. The projection's invariant fails. That is
B outermost's 16 corpus crashes, with rules that each keep the type of the node
they rewrite.

Drivers that rewrite whole nodes (A1, A3, `fixpoint(bottom_up)`) rebuild every
occurrence. They are sound for rules whose replacement has the matched node's
type. They fail as soon as a rule changes it: `filter_true` caused all of A1's
96 and A3's 26 crashes. The mechanism: one sweep rewrites `Filter(staff, true) →
staff` at one node, while an earlier rule in the same sweep had already built
`FieldAccess(Filter(staff, true), "name")` from the old form. A
`Projection{name: …} from staff` then mixes the two alignments. Forwarding
rewritten nodes to their replacement does not fix this (A1 with forwarding: 96
crashes); rebuilding everything above the rewritten node does not either (A3).
The sibling `Filter(FieldAccess(staff, "name"), true)` is not above it, but it
uses the same alignment.

Sound with every rule: normalizing constructors (A2) and `innermost` (B), which
are the same discipline. A node is in normal form before any parent is built,
and its normal form depends only on its structure, so every node that shares an
alignment is normalized the same way. Also sound: the e-graph and Cascades,
which never destroy a form and reconcile alignments by unification instead.

This is the precise version of `docs/lqp.md`'s remark that single-tier makes
sharing possible: here sharing is not optional, because nodes that read the same
filter are tied together by its alignment.

### 4. The invariants are the oracle; generated queries are the test

Across all engines and both query sets, no optimized plan returned a wrong value,
wrong type or added error. Every unsound intermediate plan failed a node's
`__post_init__` check (or `relative_field_type`'s prefix check) while it was
being built: a cardinality that should have started with another did not. The
corpus found only the `outermost` problem; the generated queries found the
rest. Per-firing verification (`verify_rules.py`:
9362 firings, all equal) names the guilty rule. A planted bug, dropping the
totality guard of `aggregate_out_of_lift`, was caught once in 2423 queries,
with the rule named.

### 5. Partial operators limit where computation may move

`/` and `%` raise on zero, and `min`, `max` and `avg` on an empty list. Hoisting
`Binary(Lift(a, d), Lift(b, d))` to `Lift(Binary(a, b), d)` evaluates the
operator on `a` and `b` even where the donor has no rows. `courses[false].(1 /
0)` succeeds and returns `[]`, its hoisted form raises. So does hoisting
`avg(Lift(students[false].cohort, d))` out of the lift. The lift rules are
therefore limited to total operators (`TOTAL_BINARY`, `TOTAL_AGGREGATES`).
Moving computation the other way, into fewer rows (filter pushdown), can only
remove errors ([Decision 5](#decisions)). An optimizer needs totality as a
property of each operator, in `ops.py`, and has to read it the same way
everywhere.

### 6. Shape-only edges and the equal-cardinality invariant

A lift reads only its donor's shape (its list lengths), and a table projection
only its input's. Every guard that asks "same shape?" is answered from types:
two nodes with equal cardinalities have equal shapes, because the annotator
creates cardinalities that way and every rule here preserves it. Merges and
`filter_true` only identify alignments of values already known to be equal.
That invariant carries donor simplification (`Lift(p, Projection(…) from in) →
Lift(p, in)`), `binary_out_of_lift` (two donors of equal cardinality are
interchangeable), and all of the restrict rules. It should be written down as an
LQP invariant if an optimizer lands. Today it holds only implicitly.

### 7. Without statistics, rule orientation is the cost model

The rewriting engines (A, B) bake in heuristics: compute before broadcasting,
read fields early, filter early. The e-graph has to state them as a cost. Tree
size cannot see the main gain: `Lift(count(students), courses)` has as many
nodes as `count(Lift(students, courses))` but does |courses| times less work. So
tree-size extraction loses most of the work saving (−8% vs −21% on the corpus).
The depth-weighted cost (4ⁿ per node at depth n) recovers it. That cost is a
stats-free assumption that every axis has a constant fan-out, and filter
pushdown would need a second assumption (a filtered axis is smaller) to be
chosen at all. For the rewrites tried here, oriented rules lost nothing to the
e-graph. Tree-size extraction found the fewest nodes (−27.8% vs −27.1%), and
depth-weighted extraction did slightly less well than A2 on work. Tree costs
count a shared class once per use, and exact DAG-aware extraction is NP-hard;
neither was a problem at these sizes.

### 8. E-graphs: what NQL adds

Three things beyond egg's standard design. Alignment unification as part of the
class analysis. Congruence closure over minted alignments (the mint table is
re-canonicalized after merges; without it, one generated query out of 300
crashed). And extraction that knows the invariants (a filter whose minted
alignment has been identified with its input's cannot become a `FilterNode`).
All rules here are oriented, so saturation always terminated, and quickly. A
commutative or associative rule would change that.

### 9. Cascades vs saturation

On the same rules and data structure, the Cascades memo gave the same plans to
within 31 nodes over 2000 queries. It needed 16× fewer rule attempts (179k vs
2.9M) and half the time. The saturation here is naive, re-matching every class
every iteration, unlike egg's incremental matching, so the attempt count
overstates the gap. Cascades' per-expression bookkeeping makes termination
trivial. Its on-demand exploration misses a rule that would match only after a
child group gains an expression that was not explored first.

### 10. Rule-writing ergonomics and debuggability

- Hand-written `match` functions: 207 lines for 16 rule functions, where
  `restrict_down` covers 9 cases and `simplify_donor` 5. Python's `match` with
  class patterns is already a pattern language. Guards and replacements are
  ordinary code.
- Pattern language: 28 rules in 202 lines, plus 271 lines of matcher and
  templates. 8 of the 28 need a Python function as replacement, because a
  projection has a variable number of fields, or because a literal has to be
  evaluated. The gain is that one rule runs in every engine and can be listed,
  counted and traced by name with its bindings (`spike/explain.py`).
  `explain_failure(pattern, node)` says where a pattern stopped matching.
- The e-graph is the hardest to explain. Why an extracted plan looks the way it
  does needs a proof of equivalence (egg's explanations), which was not built.
  Cascades is easier: each merge comes from one rule applied to one expression.

## Comparison

| | A2 normalizing constructors | A1/A3 sweeps, worklist | B strategies | C e-graph | D Cascades |
| --- | --- | --- | --- | --- | --- |
| Sound on this IR | yes | only with rules that keep the matched node's type | `innermost` yes; path-based no | yes, with alignment unification | yes, as C |
| Copes with the DAG | by construction (hash-consing) | per-node memo | memo per (strategy, node) | natively | natively |
| Cardinality invariants | checked at each construction | checked, but transient states fail them | as A2 for `innermost` | need canonical types and invariant-aware extraction | as C |
| Rule ordering / termination | rule list order; oriented rules terminate | same, plus sweep order | explicit in the strategy | none needed; saturation or a limit | once per expression |
| Explaining a result | trace of firings | trace | trace with bindings | needs proof explanations | merge log |
| Cost per query (generated) | 0.36 ms | ~1 ms | 1.7 ms (`innermost`) | 2.9–3.6 ms | 2.5 ms |
| Chooses by cost | no | no | no | yes | yes |

## Recommendations for the eventual design

1. **Smart constructors that infer types**, used by the builder as well as by
   rewrites. They replace the builder's computation of types from the annotator
   with checks against it: the builder's existing assertion that LQP type equals
   annotated type becomes the test.
2. **Hash-consing with structurally minted alignments**, so CSE is free and
   equal filters are one node. This decides how alignments are minted for the
   whole LQP ([Decision 3](#decisions), [Question 1](#open-questions)).
3. **Rules applied in the constructors** (normalize on construction), with rules
   as plain Python `match` functions to start with. A pattern language becomes
   worth its matcher once rules have to run in a second engine.
4. **Land the rewrites in order of value and risk:** field shortcut; donor and
   projection-input simplification; constant folding; lift rules with totality
   guards; then filter pushdown, which needs the outer-axis filter
   ([Question 2](#open-questions)).
5. **Make differential testing with generated queries a standing test** of the
   optimizer, alongside per-firing verification. The corpus alone would have
   missed most of what this spike found.
6. **Defer the e-graph** until a rewrite has to be chosen by cost (pushing a
   filter or not, the order of relationship traversals). By then it will need
   the three additions in finding 8, and a cost model that can say a filtered
   axis is smaller.

## Decisions

Decisions the spike made without the owner, numbered for confirmation. Each
says what was undecided, the options, the choice and why, and which results
depend on it.

1. **One prototype branch.** *Undecided:* one branch per approach, or one for
   all. *Options:* per-approach branches; one branch. *Chosen:* one branch,
   `optimizer-prototypes`, with every engine side by side. One harness, one rule
   set and one query set made the comparison like for like, and stacking the
   engines' shared substrate across branches would have cost rebases. *Depends:*
   nothing measured; branch layout only.
2. **Types are re-inferred by constructors, not stated by rules.** *Options:*
   rules state output types; rules keep the matched node's type; constructors
   infer types. *Chosen:* infer, because rules that change cardinalities
   (restrict, `filter_true`) would otherwise have to compute types by hand, and
   inference is checked against the annotator on every corpus query. *Depends:*
   every engine and all results.
3. **Minted alignments are a function of the minting node's structure.** A filter
   or outer filter mints by (predicate node, the input's cardinality up to the
   filtered axis); a group by (input node, key node). *Options:* keep the
   builder's fresh alignment per node and rename on CSE; structural minting.
   *Chosen:* structural, because CSE is then hash-consing and the restrict rules
   keep alignments without renaming. *Depends:* CSE results; the soundness
   findings (structural minting is why a rewrite inside a predicate changes the
   filter's type, finding 3); the e-graph's mint-table congruence.
4. **Correct output types may identify alignments.** *Options:* require types
   equal up to renaming (a bijection); accept any substitution of alignments.
   *Chosen:* any substitution, because removing `[true]` merges the filter's
   alignment with its input's (`{f: S @ (A,)} @ (A,)` where the original was
   `(C, A)`), and no LQP invariant requires two alignments to differ, except
   that a filter or group mints a fresh one, which the merged plan no longer
   contains. *Depends:* 18 generated queries pass only under this check (with A2).
5. **The optimizer may remove errors but not add them.** *Options:* the same
   errors exactly; remove only; free. *Chosen:* remove only. Pushing a filter
   below a division avoids dividing for rows the filter drops, and the corpus
   already treats evaluation as needed-only (`1 / 0 | 2` succeeds). *Depends:*
   the totality guards on the lift rules (finding 5); the "same result" column
   counts removed errors as same.
6. **An optimizer-only `OuterFilterNode`** (filter an outer axis by a predicate
   at a prefix of the cardinality). *Options:* no pushdown below a projection;
   pushdown by a recursive rewrite of the subgraph; a node that local rules push.
   *Chosen:* the node, because it makes pushdown local and lets the e-graph run
   it. *Depends:* all restrict results.
7. **Rule directions.** *Options:* each of these rewrites could be oriented
   either way. *Chosen:* filters move towards the leaves (below field access,
   lifts, operators); field reads move into lifts; operators and total
   aggregates move out of lifts. Pulling a field access *above* a filter (one
   filter per column) was dropped because it is the inverse of pushing the
   filter below the access, and the two together would not terminate.
   *Depends:* all rewriting-engine results.
8. **Metrics.** *Chosen:* node count (shared nodes once), and work measured by
   executing on the test catalog; optimizer time reported but not compared
   across machines. No speed claim is made for executing optimized plans.
   *Depends:* every table.
9. **The generated query set.** *Chosen:* scope-directed generation, seed 0,
   2000 queries, at least 8 LQP nodes, 20% of failing queries kept. *Depends:*
   every "generated" number.
10. **E-graph costs.** *Chosen:* tree size and depth-weighted (4ⁿ); no DAG-exact
    extraction. *Depends:* C and D results.

## Open questions

1. **Should alignments be minted structurally in the real LQP** (Decision 3),
   with the builder's alignments becoming the constructors'? That changes the
   annotator–builder agreement from identity to renaming.
2. **Should `FilterNode` filter an outer axis** (generalizing it to
   `OuterFilterNode`), or should pushdown below projections and lifts not be
   done?
3. **Is "may remove errors" the intended semantics** (Decision 5)? It decides
   which rewrites need totality guards.
4. **Should the equal-cardinality ⇒ equal-shape property become a stated LQP
   invariant?** Guards rely on it.
5. **Should optimized plans be what the playground and plan graph show,** or the
   builder's plan, or both? Optimized plans contain shared nodes the builder
   never produces (a hash-consed `Scan` read as row and as whole table) and,
   with pushdown, the new filter kind.
6. **Totality as an operator property:** a flag on `BinaryOp`/`AggregateOp`,
   or a separate table in the optimizer?

## Leftover ideas

- **Filter through group.** `Filter(Group(x, key), pred)` where `pred` reads only
  key fields equals `Group(Filter(x, pred'), key)`, with `pred'` the predicate
  per element of `x`. Groups keep the order of first occurrence, and a whole
  group is kept or dropped, so the order survives. It needs `pred` rebuilt over
  the key projection: a second explicit-substitution node, *re-base onto
  elements*, with its own push rules.
- **Dead-field pruning.** `GroupBy(Projection{…} from x, key)` keeps in `value`
  only the fields the group's type lists, so the other fields need not be
  computed. A local rule, guarded on the key not reading the dropped fields.
- **Row-independent predicates.** `Filter(x, Lift(b, x, 0))` keeps all or nothing.
  It cannot be expressed without a conditional node.
- **Incremental e-matching** (egg's) and an exact DAG extraction (ILP), to tell
  whether the e-graph's cost here is inherent.
- **Proof explanations** for the e-graph (egg's), to make it debuggable.
- **Critical-pair analysis of the rule set**, to check confluence statically
  rather than by comparing engines.
- **Per-rule property tests:** apply each rule at random positions in generated
  plans, a cheaper and more targeted form of `verify_rules.py`.

## Reproducing

On branch `optimizer-prototypes`, from `python/`:

```sh
uv run python -m spike.compare            # the results tables
uv run python -m spike.ablate             # the rule-family table
uv run python -m spike.verify_rules       # per-firing verification
uv run python -m spike.explain 'courses[count(students) > 2].{title}'
uv run python -m spike.gen 2000 > spike/generated.txt   # regenerate the query set
```
