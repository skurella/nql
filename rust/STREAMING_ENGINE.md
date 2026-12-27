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
    /// The whole result now, by lookups; for a view that was asked to keep what that needs.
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

The first step is `insert` of the one row of `K = ()` at every node, literals included: a view of an
empty source has a value too.

After that, for a node with `|K| = d`, `walk(d, path, inputs' changes)`:

- `d > 0`: each input's change is nothing, a `List`, or a `Set`. With a `Set` (a list that was or
  became null or an error, or was replaced): **reset** (below) at this level. Else merge the entries by id. An
  `Insert` in one input is an `Insert` in all that vary there (they pair the same rows), so the row's
  inputs are at hand: call `insert`, give `Insert`. `Remove`: call `remove`, give `Remove`. `Update`: walk on with
  what changed below; the place, if any input's moved, is theirs. Nothing below and no new place: no entry.
- `d = 0`: if an input is `Set` at a list the rule works on, or is null or an error there now or was
  before: reset. Else call the rule's `update`, which therefore only ever sees entries.

**Reset at a path:** `remove` every row of `K` there was under it, `insert` every one there is, from lookups `After`,
and give `Set` of what `insert` gave, or of the null or error, as `apply_per_row` does. Computing a value again
without this would leave the rule's tables describing the old one.

`insert` below the first level walks the held rows of all inputs together. `remove` drops the rule's
table entries under the path; a rule that must do more says so.

**Pairing.** Inputs start with `K` because lifts made them so, and pair because scope lined them up, not because
their alignments are equal. In debug builds and tests the walk asserts that the ids agree.

**One place writes entries.** A rule whose output is a list with ids of its own choosing (filter, match, group, slice,
distinct, lift, flatten) does not write entries. It updates its tables and names the ids it *touched*; the engine then asks
the rule, for each, its place before (or that it was not there), its place after, and the input's own change of the
element, and writes `Insert` (with the element looked up after), `Remove`, or `Update`. A row that goes and
comes back in one step, or is reached from two sides, is then right by construction.

## 3. Lookups

`look.get(node, path, when) -> Held`: the node's value at a path of as many ids as it has, up to the node's
cardinality. A shorter path gives a list. `look.field(node, path, index, when)`: one field of the
struct there; `Struct`, `Projection`, `Filter`, `Lift`, `GroupBy` and `Match` pass it on, so nothing is built to be
taken apart. `look.place(node, path, when)`: the place of the last id of the path in its list, or that it is not
there. `look.ids(node, path, when)`: the list's ids and places, without its elements.

Lookups are memoized per step, keyed by node, path and when, for functions, aggregates without a table, and lists built
by a filter, lift or match, so that a shared node is not computed once per way to it.

## 4. The rules

`p` is the path of the row of `K`. "Before" and "after" are lookups or, for a changed row, what the change says.
A node that keeps its operand's alignment keeps its ids and places; only one that mints its axis chooses them.

**Default** (whatever has no rule below). `K` = the axes the node is applied over. Insert and update call the executor's
kernel on the inputs after. A result with lists is compared with the one before (`diff`), its ids being indexes; a
scalar is `Set`, dropped where it equals the one before and that is known without a lookup. *Every node starts with this
rule; the rest are made one by one against the same test.*

**Field access.** `K` = the producer's axes. Insert: the field. Update: the field's part of a
struct change; of `Set(v)`, `Set(v.field)`.

**Struct, list literal.** `K` = the output's (the context). Update: the parts that changed.

**Projection.** The value's change. Where the input is optional at `depth`: `Set(null)` when it became
null, `Set(value after)` when it came to be.

**`asc`, `desc`, a cast without a conversion.** The operand's change, except where a null makes the cast an error.

**A cast with a conversion.** Element by element at the operand's leaves, keeping ids; for a cast of a list as a whole, a table of
the elements that fail: while there is one, the value is that error, or null under `::?`.

**Lift** (`zip_depth` z, `depth` d). `K` = the first z axes. Only the donor's first `d` axes matter: its
entries are cut there, and what is left of an update below is its place, if it moved. A new donor row gets the
producer after. A change of the producer goes under every donor row that was there and still is. This is the fan-out: a
change of a lifted value costs its donors.

**Filter.** `K` = the predicate's axes but the last. Touched: the ids in either change. There before: the predicate
before is true; after: likewise.

**Group.** `K` = the output's axes but the last. Table: `p, group key, member place -> member id`.
For each changed id: its key and place before and after. Touched groups; a group is there while it has a member, at its first
member's place; its `value` is touched at the members' ids. `value` rows lack the key's fields: a row's change is
re-indexed. The lists inside a key have indexes as ids. When the first member changes and its key is not written the same,
the key is `Set`.

**Aggregate.** `K` = the context. Table: `p -> { present, nulls, errors, total }`; `count` counts entries. For an
update or remove, subtract the element before. `min`, `max`: `p, value, place -> ()`, the first or last.
`any`, `all`: how many are true, false, null, errors; a deciding element decides whatever the errors. Gives `Set` where
the result differs from the one before. Sums of floats are exact until the end (Shewchuk's partial sums, as Python's
`math.fsum`), with `inf`, `-inf` and NaN counted apart, in the batch executor too: a sum then does not depend on
order, and taking a number out leaves what was there. Other aggregates: the default.

**Flatten.** `K` = the output's axes but the last. Ids and places are tuples of the axes' ids and
places. An outer row that goes takes its inner ids, by lookup before; one that moves moves them.

**Match** (`zip_depth` z, `depth` d). `K` = the first z axes. Tables: `p, key, target place -> target id`
and `p, key, rest of the donor's path -> ()`. The touched pairs are: each changed target row with the donors of its key before
or after; each changed donor with the rows of its key before or after. A pair was there if the target's key before
equals the donor's before, both there; it is there likewise after. A null or NaN key is in neither table. `First`: the
first row by place, before and after.

Where the filter over a match compares one value of the target's rows with values of the donor's (`ts < add_seconds(t,
-60)`), the match takes those bounds too (`within`): a pair a comparison is certainly false of is not given, which
changes nothing the filter keeps, a false conjunct deciding over an error. The target's rows of a key are then kept by
the bounded value, `p, key, value, place`, and the donors by one of their bounds, so that a donor reads what is within
its bounds and a changed target row finds the donors it can be within. A null or an error on either side leaves the pair
to the filter. With two bounds the widest distance between a donor's two is kept, so a target row does not walk every
donor past it. A single run orders each key's rows and searches them, and takes a filter of a match a run of donor rows
at a time, of about 100,000 pairs, keeping what passes (`exec/chunked.rs`).

A relational link whose rows only such a filter reads is given the bounds too: a view keeps it as a match in any case,
and a single run makes it one, reading its target whole, unless its reader seeks by key (`Reader::seeks_keys`), as a
database's does.

**Sort.** `K` as applied. Gives each entry its place: the key's bytes as ordered, then the place it had.

**Slice, index.** `K` as applied. Table: `p, place -> id`. The ids in the window before and after, compared:
with constant bounds near an end this costs the window; from the middle to the end, the rows. `xs[i]` gives `Set` when it is
another element, else the element's change.

**Distinct, union.** Table: `p, element, (side,) place -> id`. The element is the id, the first occurrence's place
its place; lists inside an element have indexes as ids, and a first occurrence that is not written the same is `Set`.
`union_all`: `(side, id)`.

**Links.** Relational ones are matches with the target read whole. A link with no `on` fields from a source of one struct (a table
of a database) is a source. A computed link (git's `parents`) reads the keys of the touched rows in one
call and keeps what it read: its data does not change.

**Recurse.** The default over `start`, `max_depth` and the nodes its bodies read that need no placeholder; a change of one that does
not start with `K` touches every row. Nodes that need a placeholder have no rule and are never looked up.

**Errors.** Where a list would become an error by one of its elements (a predicate, a group key, a sort key, a flattened
list, an element of `distinct` or `join`), the rule keeps the places of the errors in a second table; while there is one, the
result there is the first of them, and the tables go on being kept; when the last goes, the result is `Set` from lookups. No such
table where the input cannot be an error: comparisons, `and`, `or`, `not` and field reads of typed columns never are.

## 5. Before the rules: rewrites

The view starts from the plan as built, before `push_down`.

1. **Lifted out.** A node whose inputs are all lifts to the same context, of values that do not depend on its rows, is computed
   once and lifted after: `f(lift(x)) = lift(f(x))`, for field access, function, filter, group, aggregate, apply.
   `orders.{id, share: total / sum(orders.total)}` then sums once. Single runs gain as much (4.5 s became 0.03 s by hand, over
   4,000 rows).
2. **Matches.** Equality filters over a lifted list, seen through `?? false`, where neither side can be an error; and relational
   links.

## 6. What can happen, and what is kept

**Motion**, per node, a tree with the shape of its type: at a list, which of *rows come at the end*, *rows
come anywhere*, *rows go*, *rows move*, *the list is replaced*; at anything else, whether it changes. Each rule
gives its output's motion from its inputs'.

An error that makes a list one is a motion too. *Replaced*: the list may become null, an error or another, and come back; the whole
input may then be looked up. *Fails for good*: an error over rows that only come, which never goes: everything kept below is
dropped, and nothing is looked up.

**Need**, per node: whether anything may look it up. Each rule says what it looks up given its inputs' motions, and a need of
a node that keeps nothing becomes a need of its inputs. A source nobody looks up keeps no rows; reading them panics. A feed that
gives no row before an update needs its rows kept to compare. (Which *fields* are needed can come later; it saves memory only.)
`View::value()` is a need for the whole result, so it is there only for a view that asks for it.

Rules use motion to keep less: over rows that only come at the end, a group's table is one entry per group,
`min` keeps the least, a slice from the start keeps its rows and then ignores the rest, a match whose
donors never change keeps no donors.

## 7. The test

For a query, its catalog and a random sequence of changes to the catalog's values: after every step,
`apply(result, change)` equals what the executor gives on the changed catalog, order included. Where the executor's result is
an error, the view's is one too (any). `tests/maintain_mixed.rs` has sources that change in different ways at once,
several partitions and single bad rows, compared as written, and saved and loaded at every step. **Every node is checked, not only the root:** `apply(node before, its change)` equals its lookup after,
ids and places included, and inputs a node pairs have the same ids. Over the corpus and generated queries, on reshaped catalogs, with needs
on and off, with sources that only grow and sources that do anything. Changes include several rows and several
sources in one step, removed outer rows, keys that change, nulls and errors that come and go, and empty
lists. A dynamic object is compared without the order of its keys.

## 8. Errors in a standing view

A step whose result holds an error takes effect like any other: the tables are right, and `step` says the result is an error
and why. What was given before stands, and the next good step gives the change from that. An error that can never go (it
fails for good) ends the view, naming the row. A source's option `on_error: skip` is for rows known to be bad.

How an error is held, in the three places it can be:

- **The result's** errors are kept by their paths, from the result's changes, with the change that waits while there is
  one. Both are saved.
- **A kept table** is right with errors in it: a rule notes each element that makes its list one (section 4), and a step
  drops every old error before it notes a new one, places being taken over. Whether a list is or was an error is asked
  by itself (`absent`), never by building the value that was there: what keeps less than that may have dropped it.
- **Columns** (rows taken without a walk) go on top of no error. The first error value among the nodes that rows are
  taken through, computed by columns or brought by a walked step's change, gives columns up for good: the view walks
  from then on. That is saved, since the error may be one that no result shows and no table is asked for again.

## 9. Why a value is what it is

`View::why` (`maintain/why.rs`, `nq why`) takes a path into the result and gives
the source rows the value is made of, traced down the plan through the rules
(`forward`, or `behind` where a rule computes its own value), and the source
fields that chose them, read off the nodes each rule says it `chooses`. It needs
a view that keeps every node's rows. A change of a field neither names leaves
the value as it is; `tests/maintaining/why.rs` checks that.
