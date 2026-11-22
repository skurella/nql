# Alignment identity: handover

Status: design discussion with the owner, in progress. This note hands
the discussion over to another agent. It records why the work is needed,
what the owner has decided, which options remain, and the worked examples.
Terms are those of `docs/cardinality.md`, `docs/scope.md` and
`docs/lqp.md`. Where a new term is needed, it is defined where it is first
used.

## 1. Why

Two PRs are on hold: #91 (`single(x)`, an aggregate that returns the only
value) and #83 (row access `xs[i]`). Both drop an axis but keep the
element's nested list fields. So two different lists end up at the same
cardinality. `single(degrees[name = "MEng…"]).years` and
`single(degrees[name = "BEng…"]).years` are both `@ (B,)`, but they hold
different degrees' years.

This is not new with `single`. On main, a lift already does it (verified
with the test catalog, `python/tests/catalog.py`):

```
degrees.{y: years, w: degrees.{o: y.year, i: years.year}}
type: {…, w: {o: int @ (B,), i: int @ (B,)} @ (A,)} @ (A,)
```

`o` and `i` are both at effective cardinality `(A, A, B)`, but:
- `o` is the outer degree's years. The name `y` resolves in the outer
  frame and is lifted with `zip_depth` 1.
- `i` is the inner degree's years.

For the outer MSc row, `o = []` while `i = [1, 2]`.

The term this needs: an axis's lists are normally *owned* by the axis just
before it. In `degrees.years`, at `(A, B)`, there is one years list per
degree row. The **owning axis** of an axis is the earlier axis whose rows
its lists belong to. The rule above breaks in exactly two ways:

1. **A lift with `0 < zip_depth < len(donor)` whose producer has an axis
   at `zip_depth`.** That axis stays owned by axis `zip_depth − 1`, not by
   the axis just before it in the output.
2. **Dropping an axis while keeping nested lists** (`single`, index). Each
   nested list field's first axis loses its owning axis, and which row it
   came from is decided at runtime.

Before, after-the-fact checks found no other source: a test over every
query in `python/tests/queries.py` found only case 1's example (see
section 4).

## 2. Decisions so far (owner)

1. **Alignments serve node checks and display, and also optimizer
   rewrites and facts** (row counts, order, "pairable"). The alternative
   was to keep them as provenance that identifies nothing; the owner
   rejected it.
2. **The cardinality property.** In the owner's words: "Cardinality *must*
   indicate cardinality – it's in its name. If two values have the same
   cardinality, they must have the same number of elements at each depth,
   for each child – i.e. we must be able to perform an element-wise
   operation on them (NB I mean theoretically, the language doesn't need
   to support it …)." The motivation: rewrites become easier to write
   correctly, and Matlab-like element-wise operations can come back.
3. **Option A is landed as an interim step, not as the target** (section
   4).
4. **The target is C, structural alignments** (section 5).
5. **A rewrite may declare two alignments equal** (section 6), when the
   two nodes provably have the same rows in the same order.

Open: **Decision 5, D+U or E** (section 6). The recommendation is D+U
first, designed so that E can adopt it unchanged.

Settled language decisions to respect:
- Pairing is decided by scope (a name pairs with the rows of the frame it
  resolves in, via `LiftNode` `zip_depth`), never by comparing alignments.
- Operators between two lists are a type error today.
- `group` and `flatten` concatenate every axis past `K`.
- Brackets act on the last axis.

## 3. Where alignments are used today

| Use | Where | Needs an alignment to identify a list? |
|---|---|---|
| Node checks: prefix equality, "mints a fresh alignment" | `python/nql/planner/lqp/__init__.py` | no |
| Pairing | none: the scope decides; two lists can't be combined | no |
| Display: names A, B…, plan colouring and tracing | `lqp/format.py`, `nql/tooling/plan_graph.py`, `web/components/PlanGraph.tsx` | tracing does, and it already can't tell `(A, A)` apart |
| Optimizer spike (common-subexpression elimination, `filter_true`, alignment inheritance) | branch `optimizer-analysis`, `docs/optimizer-spike.md` | yes |
| Future facts | `cardinality.md`, "Alignments can carry metadata" | yes |

## 4. Interim: option A, re-mint (branch `lift-mints-fresh-alignment`)

**Rule.** In case 1, the lift mints a fresh alignment for the producer's
axis at `zip_depth`:
`output = donor ++ (fresh,) ++ producer[zip_depth+1:]`. In case 2,
`single`/index mint a fresh alignment for the first axis of each nested
list field. Deeper axes need nothing new: once an axis is fresh, the axes
under it can only come from this node.

**State.** The branch implements the lift case. Case 2 is for #91/#83 to
adopt. The branch was cut before #92 (one pass from AST to LQP), so it
must be redone on the builder.
- The annotator mints the fresh alignment, the builder reuses it, and
  `LiftNode`'s check enforces it.
- `tests/test_cardinality_shape.py` checks, for every query, that LQP
  nodes with equal cardinality produce values of equal shape.
- No value changed. Two result types and 13 LQP texts changed (a new
  letter where a lift used to reuse one).
- No Fable review has been done yet.

**Limit, and why A isn't the target.** A gives "same cardinality ⇒ same
shape", but not "same derivation ⇒ same cardinality". Two references to
the same outer list, or the same filter written twice, get different
alignments.

## 5. Target: C, structural alignments

### B vs C

**B. Record the owning axis.** Each cardinality entry becomes
(alignment, owning axis position). That fixes case 1 without new
alignments. Case 2 still needs A's re-minting, because no position names
"the row `single` picked".

**C. Structural.** An alignment is `Minted(node, slot)`: a reference to
the LQP node that mints it, plus which of its axes. Nodes are shared:
equal (kind, inputs, parameters) means one node. So equal expressions
have one alignment.

```
Alignment = Catalog(entry, field path)
          | Minted(node, slot)     # slot: "rows", "groups", "value", a field path for single/index
Filter(x, p)       mints Minted(self, "rows")
GroupBy(x, k)      mints Minted(self, "groups"), Minted(self, "value")
Index(x, i)/single mints Minted(self, path) for each nested list field
Lift (case 1)      mints Minted(self, "rows")
```

A node's type depends on its inputs but never on its own identity, so a
node mentioning itself in its type is no cycle. Since #92 the LQP builder
(`python/nql/planner/lqp/builder.py`) types each node as it creates it,
so the minting node is at hand when an alignment is minted.

| Capability | A | B | C |
|---|---|---|---|
| same cardinality ⇒ same shape | yes | yes | yes |
| same derivation ⇒ same cardinality | no | no | yes |
| common-subexpression elimination | rename alignments | rename alignments | sharing equal nodes |
| a rewrite proves two row sets equal | rename by hand per rule | same | unify (section 6) |
| type shows the owning axis | no (only in the plan) | yes | yes (`Lift`-minted) |
| facts derivable from the alignment (`Filter(A, p)` has ≤ rows of `A`) | no | no | yes |
| cost | small | large: `Cardinality` changes shape everywhere | largest: types computed on the LQP |

### Example queries

`xs` is a nested list. `+` here is Matlab-like element-wise, a possible
future feature.

| Query | main | A / B | C |
|---|---|---|---|
| `degrees.{y: years, w: degrees.{o: y.year, i: years.year}}`: `o`, `i` | `(A,A,B)` both ✗ | different (A: `B'` vs `B`; B: `B↑0` vs `B↑1`) | different (`Lift`-minted vs `B`) |
| `{m: single(degrees[name = "MEng…"]).years, b: single(degrees[name = "BEng…"]).years}` | `(B)` both ✗ | `(B₁)`, `(B₂)` | `(single₁.B)`, `(single₂.B)` |
| `degrees.{x: degrees}`: `x` | `(A,A)` ✓ | unchanged | unchanged |
| `{p: degrees.years.year, q: degrees.years.year}` | `(A,B)` both ✓ | unchanged | unchanged |
| `t.a[0].xs + t.a[0].xs` | – | rejected: each `[0]` mints | allowed |
| `t.a[x > 0].x + t.a[x > 0].y` | – | rejected: two filters | allowed |
| `t.a[0].xs + t.a[1].xs` | – | rejected | rejected (correct) |

(`B↑0`: alignment B, owned by axis 0.) `t.a[0] + t.b[0]` over lists of
scalars works under A, B and C alike: `[0]` drops the last axis, and both
sides land at the same cardinality.

Limit of C: equality is by derivation, so `x[p][q]` and `x[q][p]` get
different alignments unless a rewrite unifies them. That is conservative:
it can reject a query, never accept a wrong one.

## 6. Rewrites: D, D+U, E

C needs an answer to "what is the same node" once the optimizer rewrites
the plan.

- **D. One plan, equal nodes shared.** A rewrite replaces a node and
  rebuilds everything above it, and the new node mints new alignments. It
  breaks when a rewrite changes one use of a node but not another; the
  spike hit this ("a rule that removes a minted alignment must match every
  node kind that mints it"; "no rule may rebuild a minted node from
  different inputs"). Rejected by decision 5.
- **D+U.** D, plus a union-find over alignments: a table mapping each
  alignment to a representative, where two are equal when their
  representatives are. A rule that proves its new node has the same rows
  in the same order declares the nodes equal. The engine unifies their
  types position by position and unions the alignments it finds. This is
  the spike's "alignment inheritance".
- **E. E-graph.** The optimizer stores *classes*, sets of nodes known to
  compute the same value. Inputs point to classes. A rewrite adds the new
  form and merges classes; alignments are `Minted(class, slot)` and merge
  with them. After a merge, nodes whose inputs became the same class merge
  too. At the end, one member per class is chosen by cost.

Shared by D+U and E:
- alignments are `Minted(id, slot)`, compared through a union-find;
- rules declare "same value, same rows, same order", and types are unified
  structurally to derive the unions;
- type checking happens at build time, on the query as written, and
  rewrites only ever merge alignments.

So moving from D+U to E later changes the optimizer, not alignments.

### Worked example

`results` (test catalog):

| # | student_name | course_title | grade |
|---|---|---|---|
| 0 | Ada | Signals and Systems | 91 |
| 1 | Grace | Information Theory | 88 |
| 2 | Katherine | VLSI Design | 94 |
| 3 | Ada | Information Theory | 89 |

Query Q:

```
group(results, by: {course_title})[course_title = "Information Theory"]
  .{course_title, n: count(value)}
```

Result: `[{course_title: "Information Theory", n: 2}]`.

The rewrite pushes the filter below the group:

```
group(results, by: {course_title})[course_title = "Information Theory"]
   ⟶
group(results[course_title = "Information Theory"], by: {course_title})
```

It is sound because the predicate reads only the key:
- Group order is the order in which each key first appears. Removing rows
  whose key fails the predicate removes whole groups and doesn't reorder
  the rest.
- Each group's `value` keeps the input order and loses no rows.

#### Step 1: build as written

`R = Catalog(results)`.

| Node | What it is | Output type |
|---|---|---|
| `n1` | `Scan(results)` | `struct{student_name, course_title, grade} @ (R,)` |
| `n2` | `FieldAccess(n1, course_title)` | `text @ (R,)` |
| `n3` | `Projection(input n1, {course_title: n2})`: the key | `struct{course_title} @ (R,)` |
| `n4` | `GroupBy(input n1, key n3)` | `struct{course_title, value: struct{…} @ (V,)} @ (G,)` |
| `n5` | `FieldAccess(n4, course_title)` | `text @ (G,)` |
| `n6` | `Literal("Information Theory")` | `text @ ()` |
| `n7` | `Lift(n6, donor n4, zip_depth 0)` | `text @ (G,)` |
| `n8` | `BinaryExpr(=, n5, n7)` | `bool @ (G,)` |
| `n9` | `Filter(input n4, predicate n8)` | element of `n4` `@ (F,)` |
| `n10` | `FieldAccess(n9, course_title)` | `text @ (F,)` |
| `n11` | `FieldAccess(n9, value)` | `struct{…} @ (F, V)` |
| `n12` | `Aggregate(count, n11)` | `int @ (F,)` |
| `n13` | `Projection(input n9, {course_title: n10, n: n12})`: the root | `struct{course_title, n} @ (F,)` |

| Alignment | Defined as | Meaning | In this data |
|---|---|---|---|
| `R` | `Catalog(results)` | rows of `results` | 4 rows |
| `G` | `Minted(n4, "groups")` | groups of `n4` | S&S, IT, VLSI |
| `V` | `Minted(n4, "value")` | one list per group: its rows | `[0]`, `[1, 3]`, `[2]` |
| `F` | `Minted(n9, "rows")` | groups `n9` keeps | IT |

`V` appears under `F` in `n11`. The filter doesn't touch lists inside a
row, so `value` keeps `n4`'s alignment, now read per row of `F`. Every
value at `(F, V)` comes through `n9`, so the property holds.

Union-find after the build: every alignment represents itself. Every
cardinality comparison (node checks, the type checker) compares
representatives.

#### D+U, step 2: build the new form

| Node | What it is | Output type | Note |
|---|---|---|---|
| `n2`, `n6` | as before | | reused through sharing |
| `m1` | `Lift(n6, donor n1, zip_depth 0)` | `text @ (R,)` | |
| `m2` | `BinaryExpr(=, n2, m1)` | `bool @ (R,)` | |
| `m3` | `Filter(input n1, predicate m2)` | `struct{…} @ (R2,)` | mints `R2 = Minted(m3, "rows")`: rows 1, 3 |
| `m4` | `FieldAccess(m3, course_title)` | `text @ (R2,)` | |
| `m5` | `Projection(input m3, {course_title: m4})` | `struct{course_title} @ (R2,)` | |
| `m6` | `GroupBy(input m3, key m5)` | `struct{course_title, value: … @ (V2,)} @ (G2,)` | mints `G2`, `V2` |

#### D+U, step 3: declare `n9 ≡ m6`, unify types

```
type(n9) = struct{course_title, value: … @ (V,)}  @ (F,)
type(m6) = struct{course_title, value: … @ (V2,)} @ (G2,)
  cardinality, position 0:  F ~ G2  → union(F, G2)
  field value, position 0:  V ~ V2  → union(V, V2)
```

Union-find afterwards (the older alignment stays the representative, so
displayed names don't change):
`find(G2) = F`, `find(V2) = V`. `R2` merges with nothing: it is a
different list (2 rows vs 4).

Unifying structurally means a rule can't forget `V ~ V2`.

#### D+U, step 4: replace `n9` in its consumers

| Old | New | New type | Equal to old? |
|---|---|---|---|
| `n10` | `FieldAccess(m6, course_title)` | `text @ (G2,)` | yes, `find(G2) = F` |
| `n11` | `FieldAccess(m6, value)` | `… @ (G2, V2)` | yes |
| `n12` | `Aggregate(count, n11')` | `int @ (G2,)` | yes |
| `n13` | `Projection(m6, …)` | `… @ (G2,)` | yes |

If some consumer of `n9` had not been rebuilt, it would keep `@ (F,)`. In
plain D that would break, since `F ≠ G2`. In D+U it compares equal.

#### D+U, step 5: what's left

`n4, n5, n7, n8, n9` become unreachable and are dropped. The alignments
`F` and `V` live on as representatives, so an alignment must hold only an
identity (node id and slot), not depend on its node being in the plan.
There is one plan, so the executor and display work as today.

#### E, same query

1. **Build.** Every node goes into its own class, `c1 = {n1}` … `c13 =
   {n13}`. Inputs point to classes (`n9 = Filter(c4, c8)`). `G = Minted(c4,
   "groups")`, `V = Minted(c4, "value")`, `F = Minted(c9, "rows")`.
2. **Rewrite.** The new nodes go into new classes (`n2` and `n6` are found
   in `c2` and `c6`). This mints `R2 = Minted(cm3, "rows")`, `G2`, `V2`.
3. **Merge** `c9` and `cm6`: `c9 = {n9, m6}`. Unify the types as in D+U
   (`F ~ G2`, `V ~ V2`).
4. **No rebuild.** `n10 = FieldAccess(c9, …)` reads class `c9`, which
   holds both forms. `n4`, `n8` and the rest stay, for other rules.
5. **Repair after merges.** If Q also contained, written separately,
   `group(results[course_title = "Information Theory"], by:
   {course_title})`, building `m6` finds that node, and the merge joins
   all three forms and their alignments. D+U joins them only when the
   constructor happens to meet the same node.
6. **More rules, then stop**, at a fixpoint or a limit. Rule order doesn't
   matter.
7. **Choose one plan**: one member per class, by a cost model, e.g. `m6`
   (filter before group) over `n9`. Picking the cheapest plan with shared
   nodes is a hard problem (the spike: "an exact DAG extraction (ILP)").

### Complexity

| Part | D+U | E |
|---|---|---|
| union-find over alignments, every cardinality comparison through one helper | needed | needed |
| sharing constructor | needed | needed, keyed on input classes |
| structural unification of two types | needed | needed |
| rewrite driver | replace a node and rebuild above it (the spike had one) | match against classes with many members; repair after merges |
| stopping | each rule runs once; order chosen by hand | limits on time, size or iterations |
| choosing the plan | none | cost model plus selection over shared nodes |
| executor, LQP text, plan graph, playground | unchanged | unchanged, plus class-inspection tooling for debugging |
| rough size | a few hundred lines on top of the merged annotator/builder | several times that; the spike's prototype is a start |

### Trade-offs

**D+U**
- ✔ Small, one plan at all times, each rewrite a visible step.
- ✔ Enough for the spike's three rewrites blocked on alignment
  inheritance.
- ✘ Each rewrite commits. Rule order matters, and an early rewrite can
  block a better one.
- ✘ It finds fewer equalities by itself.

**E**
- ✔ Rule order doesn't matter, it picks by cost, and it finds equalities
  by itself. These help most on large queries.
- ✘ Much more to build. Cost grows with the number of forms (the spike
  couldn't yet say whether that cost is inherent). Choosing the plan is a
  hard problem, and it is harder to debug.
- ✘ Every rule must be valid in both directions.

## 7. Next steps

1. Owner: Decision 5, D+U or E. Recommended: D+U, keeping
   `Minted(id, slot)` plus a union-find so that E can adopt it.
2. Land A: rebase `lift-mints-fresh-alignment`, run a Fable review, split
   out the move of the shared query list into `queries.py` as its own PR,
   then open the PR. #91 and #83 then adopt case 2's re-minting.
3. A design for C. It covers:
   - the alignment representation;
   - every node kind's minting rule (filter, group, flatten, sort, union,
     single, index, lift case 1);
   - how cardinality comparison goes through representatives;
   - how display names alignments (the playground's tracing becomes
     correct by construction).

   It goes to the owner for review before implementation.
4. Open questions:
   - Which normalizations, if any, does the language spec define, so that
     "the same as written" is well defined? For example, does `x[p][q]`
     equal `x[q][p]`?
   - How do non-deterministic operations (a future `sort` with ties) mint?
     They must not be shared unless their results are guaranteed equal.
