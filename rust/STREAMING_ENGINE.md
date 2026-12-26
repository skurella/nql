# Streaming spike: the engine

How `nql::maintain` keeps a query's result current. It details section 4 of
[STREAMING_PLAN.md](STREAMING_PLAN.md) for whoever writes or reviews the code. Terms: an
element's **id** and **place**, a **path** (the ids from the outside in), a **step** (one change of
the sources), `K` (the enclosing context: here, the axes a node works row by row over).

## 1. The parts

```rust
/// A query kept current.
pub struct View { plan: Plan, root: NodeId, rules: Vec<Box<dyn Rule>>, tables: Tables, … }

impl View {
    /// Rewrites the plan (relational links and equality filters become matches) and picks a rule
    /// for each node. `sources` says how each source's rows are named and may change.
    pub fn new(…) -> Result<View, Error>;
    /// The change of the result that these changes of the sources make. The first step
    /// inserts the rows as they are at the start.
    pub fn step(&mut self, changes: Vec<(SourceId, ListChange)>) -> Result<Option<Change>, Error>;
    /// The whole result now, by lookups.
    pub fn value(&self) -> Held;
}
```

- **Tables.** What rules keep: per node, `OrdMap<Key, Stored>`, persistent. A table key is the path of
  the row of `K`, then what the rule orders by. At a step's start the tables are copied (O(1)
  each): that copy is `Before`. Rules change the current ones, which are `After`. Since nodes run
  in id order, whatever a node asks of its inputs `After` is already whole.
- **An id is one component of a `Key`,** a tuple where it has parts, so a path splits back into its ids, and
  the rows under a path are a range of the table.
- **Sources.** A source's rows are a table too: path = id, value = the row. A source that never
  changes is one insert at the first step.

## 2. The walk

For a node with `|K| = d`, `walk(d, path, inputs' changes)`:

- `d = 0`: call the rule's `update`.
- Otherwise each input's change is nothing, a `List`, or a `Set`. With a `Set` (a list that was or
  became null or an error, or was replaced): **reset**: `remove` every row there was under `path`, and give
  `Set` of `insert` of every row there is, from lookups `After`; or of the null or error, as
  `apply_per_row` gives it.
- Else merge the entries by id. An `Insert` in one input is an `Insert` in all that vary there (they
  have the same alignment), so the row's inputs are at hand: call `insert`, give `Insert`. `Remove`:
  call `remove`, give `Remove`. `Update`: walk on with what changed below; the place, if any input's
  moved, is theirs. Nothing below and no new place: no entry.

`insert` below the first level walks the held rows of all inputs together. `remove` drops the rule's
table entries under the path; a rule that must do more says so.

An input may be shorter than `K`? No: lifts have made them all start with `K`.

## 3. Lookups

`look.get(node, path, when) -> Held`: the node's value at a path of as many ids as it has, up to the node's
cardinality. A shorter path gives a list. `look.field(node, path, index, when)`: one field of the
struct there; `Struct`, `Projection`, `Filter`, `Lift`, `GroupBy` and `Match` pass it on, so nothing is built to be
taken apart. `look.place(node, path, when)`: the place of the last id of the path in its list.
A lookup of a row that is not there is a bug and panics with the node and the path.

Lookups are memoized per step for the nodes that compute (functions, aggregates by lookup), keyed by
node, path and when, so that a shared node is not computed once per way to it.

## 4. The rules

`p` is the path of the row of `K`. "Before" and "after" are lookups or, for a changed row, what the change says.

**Field access.** `K` = the producer's axes. Insert: the field. Update: the field's part of a
struct change; of `Set(v)`, `Set(v.field)`.

**Struct, list literal.** `K` = the output's (the context). Update: the parts that changed.

**Projection.** The value's change. Where the input is optional at `depth`: `Set(null)` when it became
null, `Set(value after)` when it came to be.

**Function, cast, coalesce, `has_value`, dynamic, type, and any `Apply` without a rule of its
own.** `K` = the axes they are applied over. Insert and update call the same kernel as the executor on
the inputs after. A result with lists is compared with the one before (`diff`), which keeps ids; a scalar is
`Set`, dropped where it equals the one before and that is known without a lookup.

**Lift** (`zip_depth` z, `depth` d). `K` = the first z axes. Only the donor's first `d` axes matter: its
entries are cut there, and what is left of an update below is nothing. A new donor row gets the
producer after. A change of the producer goes under every donor row there was. This is the fan-out: a
change of a lifted value costs its donors.

**Filter.** `K` = the predicate's axes but the last. For each id in either change, kept before (the predicate
before is true) and kept after: `Insert` of the row after, `Remove`, or the input's entry.

**Group.** `K` = the output's axes but the last. Table: `p, group key, member place -> member id`.
For each id: its key before and after. Per group touched: did it have a member before, has it one after,
is the first one another. So `Insert`, `Remove`, or `Update { place: the first member's, if it changed,
value: the members' entries }`. `value` rows lack the key's fields: a row's change is re-indexed.

**Aggregate.** `K` = the context. Table: `p -> Sum { present, nulls, total }`; `count` counts entries. For an
update or remove, subtract the element before. `min`, `max`: `p, value, place -> ()`, the first or last.
`any`, `all`: how many are true, false, null. Gives `Set` where the result differs from the one before.
Sums of floats are exact until the end (Shewchuk's partial sums, as Python's `math.fsum`), in the batch
executor too: a sum then does not depend on order, and taking a number out leaves what was
there. Other aggregates: computed again from lookups.

**Flatten.** `K` = the output's axes but the last. Ids and places become tuples of the axes' ids and
places. An outer row that goes takes its inner ids, by lookup before; one that moves moves them.

**Match** (`zip_depth` z, `depth` d). `K` = the first z axes. Tables: `p, key, target place -> target id`
and `p, key, rest of the donor's path -> ()`. First the target's change: for each row, its key before and
after, and the donors with that key: a `Remove` in one, an `Insert` or `Update` in the other. Then the donors':
a new row gets all that match; a row whose key changed loses the old ones and gets the new. A row on a
null key is in neither table. `First`: the value of the first row by place, before and after.

**Sort.** `K` as applied. Gives each entry its place: the key's bytes as ordered, then the place it had.

**Slice, index.** `K` as applied. Table: `p, place -> id`. The ids in the window before and after, compared:
which left, came, stayed; a row that comes in is looked up. With constant bounds near an end this
costs the window; a window from the middle to the end costs the rows.

**Distinct, union.** Table: `p, element, place -> id`. The element is the id, the first occurrence's place
its place. `union_all`: `(side, id)`.

**A computed link.** The keys of the touched rows are gathered first and read in one call. What was read is
kept (a computed link's data does not change).

**Recurse.** Run again whole for the touched rows of `K`, compared with the one before.

**Errors and nulls.** Where a rule meets an error value that the executor would make the whole list or
aggregate (a predicate, a group key, a sort key, a summed element, a flattened list), it keeps the places of the
errors in a second table; while there is one, the result there is the first of them, and when the last goes, the
result is `Set` from lookups. A rule keeps no such table where the input cannot be an error: comparisons,
`and`, `or`, `not` and field reads of typed columns never are.

## 5. What can happen, and what is kept

**Motion**, per node, a tree with the shape of its type: at a list, which of *rows come at the end*, *rows
come anywhere*, *rows go*, *rows move*, *the list is replaced*; at anything else, whether it changes. Each rule
gives its output's motion from its inputs'.

**Need**, per node, a tree too: which fields someone may look up, before or after. Each rule says what it
looks up given its inputs' motions, and a need of a node that keeps nothing becomes a need of its inputs.
At a source it says which fields of its rows are kept; with none, no rows are. A field that is not kept is
marked so in the stored row, and reading it panics.

Rules use motion to keep less: over rows that only come at the end, a group's table is one entry per group,
`min` keeps the least, a slice from the start keeps its rows and then ignores the rest, a match whose
donors never change keeps no donors.

## 6. The test

For a query, its catalog and a random sequence of changes to the catalog's values: after every step,
`apply(result, change)` equals `view.value()` and equals what the executor gives on the changed catalog,
order included. Where the executor's result is an error, the view's is one too (any). Over the corpus and
generated queries, on reshaped catalogs, with needs on (a field not kept is then found) and off, with
sources that only grow and sources that do anything. Changes include several rows and several
sources in one step, removed outer rows, keys that change, nulls and errors that come and go, and empty
lists.
