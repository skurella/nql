# Prior art for incremental maintenance of nested values
Research notes for the spike, 2026-12-26. The section to read first is "What this means for the design".

**How each source was read.** `[read]`: the relevant parts of the source code, docs or paper, at the commit in the links at the end; the second bracket is the key there. `[excerpt]`: only what a search engine quoted.
arxiv.org, usenix.org, vldb.org, materialize.com and docs.feldera.com were not reachable from this session, so where possible I read the authors' own copies on GitHub. `[memory]`: unchecked.
`[ran]`: I ran it here, on `nq` built from this tree, or as a small simulation. Anything unmarked in section 4 is my own conclusion. No performance claim was measured on NQL.

## 1. Flat engines
### DBSP and Feldera
- **Model** [read][dbsp]. A query on streams is `Q^Δ = D ∘ Q ∘ I` (integrate, run, differentiate). The chain rule pushes `Δ` into each operator. A linear operator is its own delta. For a bilinear
  one (join): `Δ(a×b) = Δa×Δb + z⁻¹I(a)×Δb + Δa×z⁻¹I(b)`: the *delayed* integrals, plus the cross term. Linear operators keep no state. `I`, `D` and join keep O(|DB|). A join costs up to
  O(|DB|·|ΔDB|).
- **Nested data is where the theory stops.** Groupings may nest to any depth, but "our definition of incremental computation is only concerned with incrementality in the outermost structures. We
  leave it to future work to explore an appropriate definition … that operates on the inner relations" [read][dbsp-spec]. So a changed inner list is a retraction of the whole outer row plus an
  insertion of the new one. Nested deltas have no theorem to inherit from DBSP.
- **Aggregates** [read][feldera-agg]. N rows, G groups, D changes, M rows in the changed groups. Integer/decimal `SUM`, `COUNT`, `AVG`: O(G) space, O(D) work. `MIN`/`MAX`: O(N) space, O(D log M)
  work; on append-only input O(G) and O(D). `ARRAY_AGG`: "very expensive", O(N) space, O(M) work. **`SUM` of floats is classed as non-linear**: Feldera will not keep a running float sum.
- **Old outputs** [read][feldera-aggregate-rs]. For a non-linear operator there are two ways to know what to retract: recompute the old value from the input, or keep the output. Feldera keeps the
  output, because recomputing scans the group and outputs are usually small. The design here picks the other way; make it a choice per node.
- **Top-k** [read][feldera-group-rs]: a "non-incremental" transformer rescans the first k of the *stored, ordered* group each step and diffs against the stored output. `ROW_NUMBER`/`RANK` without a
  small limit can change a whole group's output [read][feldera-agg].
- **Less state** [read][feldera-streaming]: `append_only` tables, `LATENESS` (old keys can no longer change, so state is dropped), temporal filters, and compile-time warnings naming operators whose
  state can grow without bound.
- **Transactions** [read][feldera-tx]: many inputs form one step, with one output delta and no intermediate results. During a transaction only key resolution and indexing happen; the views are
  computed at commit. **Storage** [read][feldera-mem]: index batches, merged and spilled to disk, behind a block cache.

### Differential dataflow and Materialize
- **Arrangements** [read][dd-arr]: an operator's index over its input is a shared, versioned structure. Many operators read one copy.
- **Delta joins** [read][mz-delta-plan][mz-opt]: one path per input. A change to input *i* looks up the other inputs' arrangements in turn; no intermediate result is stored. Considered only when
  every needed index exists.
- **The rule that makes them right** [read][mz-delta-render]: fix a total order on the *inputs*. A path from input `i` sees updates to `j` with `time ≤ t` if `i` precedes `j`, and `time < t`
  otherwise, "so each pair of matching updates interacts exactly once".
- **Reduce** [read][mz-reduce] has three classes. *Accumulable* (sum, count: a group with inverses): state per key. *Hierarchical* (min, max: associative, no inverse): a tree of buckets, so a
  deletion re-reduces O(log) small buckets, not the key's rows. *Basic* (`array_agg`, `string_agg`): recompute the key. The docs call materializing `array_agg` "an incremental view maintenance
  anti-pattern" and advise keeping the rows flat and aggregating on read [read][mz-array-agg].
- **Monotonic plans** [read][mz-topk]: append-only input lets top-k keep k rows and min/max one value. Any retraction needs the other plan.
- **Errors** travel in a *separate* collection beside the rows, and a delta join must take care not to count an input's errors once per path: the factors "compound multiplicatively through a nested
  plan until the `Diff` overflows" [read][mz-delta-render].

### DBToaster and F-IVM
- **Higher-order deltas** [read][dbtoaster]: also materialize the delta query, its delta, and so on. Without nested aggregates each is simpler than the last and the final one is constant, so updates
  become additions: no joins, but many views.
- **Nested aggregates break this** [read][dbtoaster]. When a correlated subquery's delta is non-zero, the outer delta is "not simpler than the original" and "computes the nested aggregate twice:
  once to obtain the original value, and once … incorporating the delta". Re-evaluation is sometimes cheaper, so a cost heuristic decides per delta.
- **F-IVM** [read][fivm]: one tree of views, factorized, with aggregates over any ring. The implementation supports only group-by `SUM` over natural joins.

## 2. Nested values
### Koch, Lupei, Tannen: IVM for collection programming (PODS 2016) [read][koch]
- The closest paper I found to this problem. Everything in the positive nested calculus on bags has an efficient delta **except `sng(e)`, a nested list whose contents depend on the database**:
  changing `sng(e)` to `sng(e ⊎ Δe)` means removing and re-adding it.
- They say the hard part of a deep update "does not lie in designing an operator that navigates the structure of a nested object and applies the update to the right inner bag, but doing so while
  providing useful re-writing rules wrt. the other language constructs". Test for us: a nested change needs a rule for **every** node kind, not only an apply function.
- **Their answer is shredding.** Replace the inner bag by a label (its defining expression and the outer variables it reads) and keep a dictionary label → contents. A deep update is then an ordinary
  addition to one dictionary entry. New labels must be initialized (O(n) each), as a new outer row must. Labels also stop copies: in `X × Y` an update to an inner bag of `X` is applied once, not per
  row of `Y`.
- **Even so, fan-out is real.** For their example (each movie with its related movies) maintenance is O(nd + d²) for d changes to n movies, against Ω((n+d)²). It is not O(d).
- **Out of scope**: predicates that test bags, negation, bag subtraction and emptiness tests, because their deltas need the original input. I found no treatment of order or of aggregates. NQL has
  all of these.

### Query shredding and TraNCE
- Cheney, Lindley, Wadler [excerpt][shred]: a query with a nested result becomes a fixed number of flat queries, one per list level of the result *type*, joined by indexes that identify the context.
  It is a compilation method and does not treat updates. TraNCE [excerpt][trance] uses the same form at scale: a flat top-level bag plus a tree of dictionaries.
- For us: the ids `(outer id, inner id)` *are* these labels. Nested changes and shredded flat deltas carry the same information, so a node may use whichever is cheaper.

### Ordered nested views: VOX
- Dimitrova, El-Sayed, Rundensteiner (ER 2003) maintain ordered XQuery views by encoding node identity *and* order in keys. The algebra then works on **unordered** bags, most operators stop being
  order-aware and become distributive over updates, and inserts need no renumbering [excerpt][vox]. That is the id + place idea, with one lesson: only operators that *read* order should handle
  places.

### Incremental lambda calculus
- A change structure is a set `V`, a set of changes `ΔV(v)` **that depends on the value `v`**, `⊕` and `⊖`, with `v ⊕ (u ⊖ v) = u`. A nil change satisfies `v ⊕ nil(v) = v` [read][ilc-agda]. A
  derivative takes *both* the base input and its change: `f(a ⊕ da) = f(a) ⊕ f'(a, da)` [memory of the statement].
- A derivative is **self-maintainable** if it uses only the changes, never the base input; only then can its cost be independent of the input size [excerpt][ilc]. The later cache-transfer work adds
  stored intermediate results for the others [excerpt][ilc-cts].
- For us: validity depends on the old value (`remove(7)` is meaningless when 7 is absent), so state it as a precondition and check it in debug builds. Classify each node: self-maintainable / needs
  its input's old or new value / needs an index or accumulator.

### Zero (ZQL): the closest system [read][z-op]
- **Interface.** `Input.fetch(req) → ordered stream of nodes`, `Output.push(change)`. A node is a row plus *lazy* relationship streams. `req` has an equality `constraint`, a `start` row
  (`at`/`after`), `reverse`, a filter, and `countOnly`. So a lookup is a **keyed, ordered range read with a start and a direction**, not only "by id".
- **Changes** [read][z-change]: `add(node)`, `remove(node)`, `child(node, {relationship, change})`, `edit(node, oldNode)`. `edit` carries the old row, and `remove` the removed node, so consumers do
  not look those up.
- **An edit is legal only if it changes no relationship.** Edits of a join or partition key are split at the source into remove + add [read][z-mem]; the join asserts this [read][z-join]. An `edit`
  crossing a filter becomes an add or a remove [read][z-split].
- **Join** [read][z-join] stores only an index join key → parent keys, to find parents or skip the fetch. It pushes one `child` change *per matching parent*.
- **Old against new is their hardest code.** The source holds the in-flight change as an *overlay* with an epoch per connection, so a fetch sees the change only on connections that were already told
  of it [read][z-mem]. A join that has pushed to parents 1..i keeps a position, so that a fetch of parent i+1 still shows the *old* children (`generateWithOverlay`) [read][z-utils]. Two immutable
  versions would avoid this.
- **Take** [read][z-take] stores `{size, bound}` per partition, and requires an order that includes the primary key. An add below the bound evicts the bound row, which needs a *reverse* read for the
  new bound. A remove leaves a deficit.
- **Two phases** [read][z-op]: `push` carries changes; `reconcile`, after everything has settled, lets Take refill and min/max re-read. They state why: re-reading during the push "could read
  operators upstream (e.g. an `EXISTS` under an `OR`) before they have settled" [read][z-agg].
- **Exists** [read][z-exists] keeps no count: it re-reads the size on each relevant child change. A child add giving size 1 turns `child` into `add` of the parent; a remove giving 0 turns it into
  `remove`, and it must put the removed child back into the removed node by hand. The subquery is capped at a few rows, so counting is cheap.
- **TakeGate** [read][z-gate]: without it, one child change fetches all matching parents, "thousands", when Take needs a few. Limits must push down into fan-out.
- **Aggregates** [read][z-agg]: count/sum/avg hold `{count, sum, nonNull}`. For min/max, removing the extreme marks the group dirty and re-reads *the whole group* in `reconcile`. No index.
- **Diamonds** [read][z-acc]: `OR` branches are forked, and their outputs are collected and merged into *one* change, with a hand-written table of cases. A push carries one source row, so several
  operands rarely change in one step; the design's batches lose that protection.

## 3. Lookups, demand, and production limits
### Noria: partial state and upqueries [read][noria-thesis]
- State may be missing. A read of missing state sends an *upquery* to the nearest stateful ancestor, and the answer flows down through the ordinary operators.
- **Anomalies they had to rule out**: double application (the answer already contains a delta still in flight), skipped deltas, races when paths diverge and meet, lost deltas, deadlock when an
  answer itself needs missing state. The cause is that lookups see *another version* than the delta.
- **Glitches remain**: `rows where value = max(value)` "may perpetually produce no results", since the two paths update at different times. A chain of three unions gives eight upquery paths:
  **paths, not nodes, set the cost of lookups in a DAG**.
- **Not supported**: correlated subqueries, min/max, inequality parameters, and top-k refill: it keeps the top 2k and hopes; after enough removals the list "may eventually hold none of the actual
  top items". It has no *ordered* index to query.
- For us: our lookups are synchronous, in one process and at a chosen version, which removes all the races. The 2^depth cost and the need for ordered indexes stay.

### Self-adjusting computation, Adapton, Salsa
These record which computation read what, and re-run what a change dirtied. SAC propagates eagerly; Adapton only for demanded results [excerpt][adapton]. Salsa compares a re-run's result with the
old one and, if equal, "backdates" it so its readers do not run; *durability* skips checks for inputs that rarely change [read][salsa]. They work on whole values: a change to one list element
re-runs any function that read the list. That is also the right fallback for nodes without a rule.

### RisingWave, pg_ivm, Databricks, Snowflake
- **RisingWave** [read][rw-agg][rw-minput]: min/max, `array_agg` and `string_agg` keep the group's *input* in an ordered table with a cache of the first few. Top-n caches the window *plus the rows
  after it*, refilling from the table when that runs out [read][rw-topn]. Delta joins over shared indexes [excerpt][rw-delta].
- **pg_ivm** [read][pgivm]: no `ORDER BY`, `LIMIT`, window functions, `HAVING` or subqueries with aggregates. Deleting the min/max recomputes the group. Float `sum`/`avg` "is unsafe". When several
  tables change it rebuilds each table's *pre-update* state in the delta query [read][pgivm-c].
- **Databricks Enzyme**: on every refresh a cost model chooses incremental or full; planning failures fall back to full [excerpt][enzyme]. Global and local limits are not incremental;
  non-deterministic expressions force a full recompute; window functions need `PARTITION BY`; some operations need row ids from the source [excerpt][dbx].
- **Snowflake dynamic tables**: `AUTO` picks incremental or full once, at creation; a newer `ADAPTIVE` mode (preview) reinitializes when the change is too large [excerpt][snow-modes]. Not
  incremental: subqueries outside `FROM`, non-equality outer joins, exact percentiles, `INTERSECT`/`EXCEPT` [excerpt][snow].
- For us: say which nodes fall back and why, for example in `nq explain`.

## 4. What this means for the design
### 4.1 Take and leave
| From | Take | Leave |
| --- | --- | --- |
| DBSP/Feldera | One step = one consistent version of all inputs, one output change; the bilinear rule; unbounded-state warnings; top-k by re-reading k rows | Flat weighted rows for nested values; storing every operator's integral |
| Differential/Materialize | Shared indexes; the input order that decides `≤` or `<`; bucketed min/max; append-only plans | Multi-version times (one writer, one step needs only old and new) |
| DBToaster/F-IVM | Per-node choice of delta or re-evaluation; `(count, sum)` as one accumulator | Materializing deltas of deltas |
| Koch et al., shredding | Labels: a broadcast list is stored and changed *once* and referred to by many rows | Flattening the whole plan; NQL's nodes are already pointwise over axes |
| ILC | Laws as property tests: `apply(old, change) = new`; a nil change; changes valid only for a given old value | Differentiating functions |
| Zero | `add/remove/child/edit`; fetch by constraint, start and direction; settle first, then refill; exists as a size test | Overlays; one row per step; min/max without an index |
| Noria | Lookups through stateless nodes to the nearest stored one | Asynchronous lookups; missing state; top-2k |
| Salsa | Stop where the new value equals the old; skip unaffected subplans | Whole values as the unit of change |

### 4.2 Problems in the design, with counterexamples
- **P1. "Same cardinality, same ids" is false today.** `docs/directions/2026-11-23-alignment-identity.md` gives the case, a lift that regroups. With MEng having years 1, 2 and MSc year 5:
  `degrees.{y: years, w: degrees.{o: y.year, i: years.year}}` gives `w = [[{o: [1, 2], i: [1, 2]}, {o: [1, 2], i: [5]}], …]` [ran]. By that page `o` and `i` are both at `(A, A, B)`, but their third
  axis holds different rows. The language rejects `o + i` today. Combining by id is safe because *scope* made the operands line up ("alignments decide no pairing", invariant 7), not because the
  alignments are equal. *Fix*: a lift that regroups mints a fresh alignment (already planned), and debug builds assert equal id sets at every pointwise node.
- **P2. Two operands change in one step.** For `a * b` going from `2 * 10` to `3 * 20` the change is 40. Both lookups at the new version give 50; both at the old give 30 [ran]. For the match node:
  the customer's id and the order's `customer_id` both go from 1 to 2. `Δc` against new orders plus *old* customers against `Δo` is right. With new customers in the second term the new pair is
  inserted twice and the old one never removed [ran]. *Fix*: a pointwise node computes the new value from new operands, once per changed id (no bilinear terms). A match node fixes the order: outer
  changes see the new inner list; inner changes see the *old* outer rows. Keyed writes (`set id → value`) hide double inserts but not missed removals.
- **P3. Accumulators and indexes need two versions too, not only the sources.** `rows.{id, share: v / sum(rows.v)}`: a row's *old* share (needed by a sum or an index above it) uses the old total. If
  the accumulator was updated in place, the lookup mixes the old `v` with the new total. *Fix*: persistent maps for them too, or keep `(old, new)` for touched keys until the step ends.
- **P4. On-demand evaluation of a DAG is exponential.** Twenty nodes, each reading the previous one twice (`x.{b: a + a}.{c: b + b}…`; the builder shares the node): 2,097,151 evaluations, against 21
  with a memo [ran]. *Fix*: a memo per step keyed `(node, row ids, version)`. Even then a lookup costs the nodes between it and the nearest stored value, so a long stateless chain read by many rows
  deserves a stored node. That is a cost decision (Feldera stores outputs, Zero does not), so "nodes keep no copy" should be a default and not a rule.
- **P5. A lookup by id is not enough.** The rules also need: all inner ids of an outer id; rows by key (match, group members); the row *after* place p and the row *before* it (refill, new bound);
  the n-th element and the rank of a place (`xs[i]`, `xs[a:b]`, negative indexes). *Fix*: the lookup interface is `get(id)`, `range(start, direction)`, `by_key(key)`, `nth(n)`, `count()`, with the
  last two from a count-augmented tree. Without one, `xs[100:]` is O(n) for each insert at the front.
- **P6. Ids that cannot be traced to a source row.** A group, a `distinct` element, a deduplicated `union` element and a `recurse` element exist because *some* row gave them. "Does group k still
  exist?" cannot be answered by looking up k in the sources; it needs an index key → members (or a count). So "sources are the one thing materialized" holds only below the first such node. JSON
  lists without a key and duplicate CSV rows have no natural id either: by position, an insert at the front changes every id. *Fix*: an occurrence number for equal rows, or diff the list when its
  document changes, and say so.
- **P7. Order keys.** *Moves cascade*: `flatten`'s place is `(outer place, inner place)`. Moving one outer row with 10,000 inner rows changes 10,000 places. *Fix*: keep the pair structured (a tree
  of trees) and resolve it only where order is read; a flat byte key makes this O(inner). *Concatenated bytes are ambiguous*: `("a", "bc")` and `("ab", "c")` must not collide, so each part needs a
  prefix-free, order-preserving encoding, with bytes inverted for `desc`. `-0.0 = 0.0`, NaN and null need fixed places. *Inserting between two elements makes keys grow*: 1,000 inserts at one spot
  gave 126-byte keys with byte midpoints [ran]. Only sources with free positions need this; primary keys and offsets do not. *An update that moves*: `sort(rows, by: {v})[:2]` when a row's `v` goes
  from 3 to 9 is a remove and a refill for the slice, not an update. The consumer needs both the old and the new place.
- **P8. Groups in order of first occurrence.** For ids 1, 2, 3 with `s` = a, b, a: the groups are `a, b`. Delete row 1 and they are `b, a` [ran]. A deletion *moves* a group, so its place is a **min
  under deletes** and needs an ordered index of its members. The key shown is also the first one seen: grouping `-0.0, 0.0` shows `-0.0` [ran], and removing that row changes the key. `distinct` and
  `union` have the same problem. *Owner's question*: `ordering.md` (planned) says `group` gives an unordered table, so a group's place could be its encoded key, or its order of creation. That makes
  the problem vanish, but results then differ in order from the batch executor.
- **P9. Removed and moved outer rows.** Removing a customer must drop that customer's entries in every accumulator and index below, and tell a `flatten` above about each inner row: O(inner), and
  only the *old* version still has them. Changing a customer's id replaces the whole matched list; changing an order's `customer_id` is a remove under one parent and an insert under another. *Fix*:
  key inner state by outer id first, so it is dropped as a subtree. Define remove + insert of one id in one step: it must become *one* replacement, or a map from ids to changes cannot hold it.
- **P10. Fan-out of lifts.** One changed `v` changes *every* row of `rows.{id, share: v / sum(rows.v)}`: n changes, unavoidable once each row really differs. But `rows.(rows.id)` [ran] copies the
  list per row, so one insert is n inserts into an n² result. *Fix*: a lifted value stays a reference to one shared value, and its change is one "in every row, this change", expanded only where rows
  stop agreeing. This is Koch's label. A scalar of an outer row used in an inner list (`x.{inner.(v + k)}`) costs O(inner list) per change of `k`.
- **P11. Min/max under deletes.** With only the current max, deleting it re-reads the group; a queue that always removes its max costs O(n²) in all. *Fix*: an ordered index per group (O(log n), O(n)
  state), or buckets, or the few best values with a re-read when they run out. For append-only sources one value is enough. Choose from what the source can do.
- **P12. Running sums.** Floats: `sum([1e16, 1.0])`, then delete `1e16`: the running sum gives 0.0, the batch answer is 1.0 [ran]. `sum([0.1, 0.2, 0.3])` and `sum([0.3, 0.2, 0.1])` already differ in
  the executor [ran]. An `inf` or NaN can never be subtracted out again; nor can an overflow, as `Total.exact` stays `None`. *Fix*: recompute float sums over the group, or an exact accumulator (then
  the batch executor must use it too for equal results); count inf/NaN apart; sum integers wider than the result.
- **P13. Errors, and nulls, at the list level.** A filter whose predicate fails for *one* row makes the *whole list* an error: `rows[10 // (v - 3) > 0].id` with one `v = 3` [ran]. Fixing that row
  turns an error into n rows. The design's list change has no way to say "the list itself became an error, a null, or a list again". *Fix*: a third form at every level, `replace(value)`. A filter
  keeps maintaining its ids underneath and keeps the *set* of failing ids; the list is an error while that set is non-empty. Aggregates likewise. Never store only one error: when two rows fail and
  one is fixed, the other must show. Errors no result reads must not be raised.
- **P14. The indexed match node can change error behaviour.** In `orders[customer_id = c.id and 10 // qty > 1]` the index visits only matching orders. `and` is an error only where the other side
  does not decide, so skipping the others is safe, in either operand order. But in `orders[10 // qty > 1][customer_id = c.id]` one `qty = 0` of *any* customer fails the first filter for all of them
  [ran]. *Fix*: take only equality conjuncts that cannot fail (`optimize.rs` has such a list) and never move past another filter. The node needs an index in *both* directions: customer → orders, and
  order key → customers. Inequality correlations need an ordered index, and may still touch O(n) pairs.
- **P15. Limit and top-k refill.** `sort(rows, by: {v})[:2]` is `[1, 2]` [ran]. Deleting row 1 needs row 3, which was never sent. *Fix*: refill in a second phase, once all inputs have settled,
  reading `range(after the bound)`. The read goes through the operators below: if a selective filter sits there and nothing is stored after it, finding one more row can scan everything. Either index
  the filter's output or cache rows past the limit (RisingWave). `[a:b]` shifts two boundary rows per insert.
- **P16. Glitches.** `rows[v = max(rows.v)!].id` is never empty for non-empty `rows`. Emit after the filter sees the new row but before it sees the new max, and it can be. *Fix*: visit nodes in
  topological order (node ids already are one), let each node take *all* its inputs' changes at once, and emit one change at the end. Zero pushes depth-first, which is why it needs merge tables.
  Refills run in the same order, so a node above a slice waits for the slice's refill.
- **P17. Rules that need the whole list.** A list as a group key, `xs = ys`, `join(xs, ", ")`, a cast of a whole list, package functions: the node re-reads the full list, O(list) per change.
  `recurse` with deletions is worse: an element can stay reachable by another path, and its breadth-first order can shift. *Fix*: re-run these for the affected outer rows, compare with the stored
  old value, and send nothing if equal.

### 4.3 What can and cannot be claimed about cost per change
Take a step with d changed source rows and n rows in all.

**Can be claimed**, given P1–P5, with depth and plan size constant:
- Pointwise nodes, filters and field access: O(d) evaluations, plus O(log n) per lookup *when every aggregate, sort or list read on the way to a stored value has its own state*.
- `count`, and integer or decimal `sum`/`avg`: O(1) per changed element, O(groups) state. Exists/empty tests: the same, with a count.
- Min/max, `sort`, and constant slices over an ordered index: O(log n) + O(k), with O(n) index entries (ids and keys, not rows).
- Equality match: O(log n + matches) per changed row on either side.
- State: one copy of the source rows some lookup needs, plus the indexes. A plan of only pointwise nodes and `count`/`sum` over an *append-only* source needs no rows at all.
- No glitches: each step's result equals the batch result for that version. This is testable: `apply(old, change) == batch(new)`.

**Cannot be claimed:**
- *"Proportional to the change in the input."* Fan-out (P10), a changed outer key, or a changed scalar lifted over a list all exceed it. Koch's bound for one nested self-match is already O(nd + d²).
- *"Proportional to the change in the output."* Work can be done for nothing: a re-read max that is unchanged, a refill that scans past a selective filter, a changed row that every filter drops.
- *"Nodes keep no copy."* `group`, `distinct`, `sort`, match nodes and min/max each hold up to one entry per input row.
- *"Never recomputes."* Float sums, whole-list functions, `recurse`, and error ↔ list transitions recompute at least a group or a list.
- *"Cheaper than a re-run."* For a large d, or many deletes, a re-run wins (Enzyme and Snowflake's `ADAPTIVE` choose one at run time). Keep a re-run path and switch above a threshold; use the batch
  executor for the first load.
- *"Bounded memory over an endless log"* fails for anything that can look back, unless a window or lateness says what may be dropped. Report it statically, as Feldera does.

**Suggested order of work** [recommendation]: (1) the change type with `replace`, `apply` and `diff`, with property tests against the batch executor on generated plans and multi-row steps; (2) one
topological pass, old/new persistent versions and a per-step memo, with "re-run and diff" as every node's default rule, so all plans are correct from the start; (3) real rules where they matter:
pointwise, filter, count/sum, match, group, then ordered index, slice and min/max; (4) shared changes for lifts; (5) `explain` names the nodes still on the default rule. Decisions for the owner: the
order of groups (P8), exact or batch-equal float sums (P12).

## Links
- DBSP, Feldera: [dbsp](https://github.com/mihaibudiu/mihaibudiu.github.io/blob/eef302c/work/budiu-vldb25.pdf) · [dbsp-spec](https://github.com/mihaibudiu/mihaibudiu.github.io/blob/eef302c/work/dbsp-spec.pdf) · [feldera-agg](https://github.com/feldera/feldera/blob/5c66aaa/docs.feldera.com/docs/sql/aggregates.md) · [feldera-aggregate-rs](https://github.com/feldera/feldera/blob/5c66aaa/crates/dbsp/src/operator/dynamic/aggregate.rs) · [feldera-group-rs](https://github.com/feldera/feldera/blob/5c66aaa/crates/dbsp/src/operator/dynamic/group.rs) · [feldera-streaming](https://github.com/feldera/feldera/blob/5c66aaa/docs.feldera.com/docs/sql/streaming.md) · [feldera-tx](https://github.com/feldera/feldera/blob/5c66aaa/docs.feldera.com/docs/pipelines/transactions.md) · [feldera-mem](https://github.com/feldera/feldera/blob/5c66aaa/docs.feldera.com/docs/operations/memory.md)
- Differential, Materialize: [dd-arr](https://github.com/TimelyDataflow/differential-dataflow/tree/f9ccd50/mdbook/src/chapter_5) · [mz-delta-plan](https://github.com/MaterializeInc/materialize/blob/17dbd0e/src/compute-types/src/plan/join/delta_join.rs) · [mz-delta-render](https://github.com/MaterializeInc/materialize/blob/17dbd0e/src/compute/src/render/join/delta_join.rs) · [mz-opt](https://github.com/MaterializeInc/materialize/blob/17dbd0e/doc/user/content/transform-data/optimization.md) · [mz-reduce](https://github.com/MaterializeInc/materialize/blob/17dbd0e/src/compute-types/src/plan/reduce.rs) · [mz-topk](https://github.com/MaterializeInc/materialize/blob/17dbd0e/src/compute-types/src/plan/top_k.rs) · [mz-array-agg](https://github.com/MaterializeInc/materialize/blob/17dbd0e/doc/user/content/sql/functions/array_agg.md)
- Papers: [dbtoaster](https://github.com/dbtoaster/dbtoaster.github.io/blob/a927f37/papers/pvldb2012-dbtoaster.pdf) · [fivm](https://github.com/fdbresearch/FIVM/blob/e55304d/README.md) · [koch](https://github.com/dbtoaster/dbtoaster.github.io/blob/a927f37/papers/pods2016-ivmcp.pdf) · [shred](https://arxiv.org/abs/1404.7078) · [trance](https://arxiv.org/abs/2011.06381) · [trance-gh](https://github.com/jacmarjorie/trance) · [vox](https://link.springer.com/chapter/10.1007/978-3-540-39648-2_14) · [ilc](https://arxiv.org/abs/1312.0658) · [ilc-agda](https://github.com/inc-lc/ilc-agda/blob/39bb081/Base/Change/Algebra.agda) · [ilc-cts](https://ps.cs.uni-tuebingen.de/publications/giarusso19incremental.pdf) · [adapton](https://drum.lib.umd.edu/items/b7401a53-964b-4f78-8b2d-a93ab750bb0a) · [enzyme](https://arxiv.org/abs/2603.27775)
- Zero: [z-op](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/operator.ts) · [z-change](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/change.ts) · [z-mem](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/memory-source.ts) · [z-join](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/join.ts) · [z-utils](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/join-utils.ts) · [z-split](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/maybe-split-and-push-edit-change.ts) · [z-take](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/take.ts) · [z-gate](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/take-gate.ts) · [z-exists](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/exists.ts) · [z-agg](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/aggregate.ts) · [z-acc](https://github.com/rocicorp/mono/blob/3390fb2/packages/zql/src/ivm/push-accumulated.ts)
- Others: [noria-thesis](https://github.com/jonhoo/thesis/tree/c415735) · [salsa](https://github.com/salsa-rs/salsa/blob/d9fd956/book/src/reference/algorithm.md) · [rw-agg](https://github.com/risingwavelabs/risingwave/blob/1eab141/docs/dev/src/design/aggregation.md) · [rw-minput](https://github.com/risingwavelabs/risingwave/blob/1eab141/src/stream/src/executor/aggregate/minput.rs) · [rw-topn](https://github.com/risingwavelabs/risingwave/blob/1eab141/src/stream/src/executor/top_n/top_n_cache.rs) · [rw-delta](https://risingwave.com/blog/shared-indexes-and-joins-in-streaming-databases/) · [pgivm](https://github.com/sraoss/pg_ivm/blob/678c378/README.md) · [pgivm-c](https://github.com/sraoss/pg_ivm/blob/678c378/matview.c) · [dbx](https://docs.databricks.com/aws/en/ldp/incremental-refresh) · [snow](https://docs.snowflake.com/en/user-guide/dynamic-tables/supported-queries) · [snow-modes](https://docs.snowflake.com/en/user-guide/dynamic-tables/refresh-modes)
