# Streaming spike: plan

What this spike answers: what is a change to an NQL value, which queries can be kept
current as their inputs change, at what cost, and how does it feel to use? Decisions are
numbered in [STREAMING_SPIKE.md](STREAMING_SPIKE.md) (S1, S2, …); prior art is in
[streaming-research/](streaming-research/); this file is the design and the split of the
work. It continues [PACKAGES_PLAN.md](PACKAGES_PLAN.md).

## 1. What we want to write

### A user

```sh
# Rows as they come: any query whose rows never change once they are out.
nq --follow 'it[level::text = "error"].{ts, msg}' app.ndjson

# A result that changes: a table that redraws on a terminal, lines of changes in a pipe.
nq --follow 'group(it.{level: level::text}, by: {level}).{level, n: count(value)}' app.ndjson

# The same query, over a database, kept current as rows are inserted, updated and deleted.
nq --follow 'customers.{id, name, spent: sum(orders.total)}' postgres://localhost/shop

# Its changes go to another process, which holds the same value.
nq --follow QUERY postgres://localhost/shop -o - -t changes | ssh other nq --follow it changes:-

# What will this keep in memory, and when is a result final?
nq explain --follow QUERY INPUT
```

```yaml
# nq.yaml
sources:
  shop:   postgres://localhost/shop
  clicks: {package: kafka, brokers: localhost:9092, topic: clicks,
           type: "struct(user: int, url: text, ts: timestamp)",
           event_time: ts, lateness: 30s}
queries:
  spend: shop.customers.{id, name, spent: sum(orders.total)}
  per_minute: |
    group(clicks, by: {url, minute: truncate(ts, "minute")}).{url, minute, n: count(value)}
views:                                   # what `nq run` keeps current; the query of the same name, or `query:`
  spend:      {to: "postgres://localhost/reports?table=spend", every: 10s}
  per_minute: {to: out/per_minute.ndjson, final: true}     # each row once, when it can no longer change
  live:       {query: per_minute, to: report}              # a sink named under `sinks:`
state: .nq/state                         # where a restart continues from
```

`nq run` keeps every view current; `nq run spend` one. Killed and started again, it goes on
where it was, without losing or repeating anything.

There is no streaming syntax. A window is a `group` key; a stream join is a filter or a link;
what is late, what is final and where state lives are configuration.

### An author of a source that changes

```rust
impl Reader for Table {
    fn feed(&self) -> Option<Feed> { Some(Feed::new(self.log.clone(), "orders").keyed(&["id"])) }
    …
}
impl Log for ReplicationSlot {
    /// The rows as they are, then what happens to them; or, given a position, what happened after it.
    fn open(&self, tables: &[Wanted], from: Option<&Position>, run: &Run) -> Result<Box<dyn Commits>> { … }
}
```

An author gives rows: `Insert(row)`, `Update { before, after }`, `Delete(row or key)`. The session
makes them changes.

## 2. The ideas

1. **One meaning.** At every moment, the result is what running the query on the input so
   far gives. So the executor is the oracle: *apply the output's change to the old result, and
   you have the query's result on the new input*, order included. One property test covers
   everything.
2. **An alignment has a value at run time: the ids of its rows.** Each element of a list has an
   **id**, decided by the node that mints the list's alignment. Two values at the same
   cardinality have the same ids at each axis, so a pointwise node pairs changes by id and
   needs no join. This is `alignments.md`'s "the same rows in the same order", as data.
3. **A change has the shape of the value.** A tree: which fields, which ids, down to what
   changed. One quantity deep in a customer's document is one path.
4. **Nodes keep indexes and sums, not rows.** When a node needs a row's value from before or
   after the change, it looks it up through the plan: nodes that keep nothing compute it from
   their inputs, down to the source's rows. Those are kept once, only the fields that are
   looked up, and only where some node looks anything up. Over a log that only grows, nothing
   is looked up and nothing is kept.
5. **The same plan.** Maintaining a query uses the LQP it already has, after rewrites that
   help a single run as well (a filter by equality over a broadcast list becomes an indexed
   match). A static analysis says for each node what can happen to its rows, what it keeps, and
   when its rows are final. `nq explain` shows that.
6. **A window is a group whose key bounds event time.** `truncate(ts, "minute")` is declared
   monotone and `ts` is the source's event time, so a group is final once the truncated
   watermark has passed its key. Any monotone function of event time gives windows: `ts::date`.
7. **State is an NQL value, so storing it is writing its changes.** A checkpoint is a keyed list
   of `{node, key, value}` and the positions it is at. Whatever package can apply changes to a keyed
   list can hold state: a file, SQLite, Postgres.
8. **Changes stay out of the query language; a log of changes is data.** What a value *was*
   is not a function of what it is, so `changes(orders)` has no meaning in one run. Written down,
   a log of changes is an ordinary list to query, and reading it applied gives the value.

## 3. Changes (`nql::change`)

### Ids and places

An **id** names an element within its list. A **place** orders the elements of a list. Both are
a `Key`: values encoded as bytes whose order is NQL's order of values, in the manner of
FoundationDB's tuples. Keys concatenate, so the way to a nested element (its **path**) is one
key too, and any ordered store can hold them. A key can be read back as values.

Nearly always the place is the id. It is not where a result has an order of its own:

| List | Id | Place |
| --- | --- | --- |
| rows of a table with a key | the key's values | the id |
| lines of a file, records of a topic | byte offset; (partition, offset) | the id |
| rows of a table with no key | the row's values and a number among equals | the id |
| a list inside a row, a list literal | its index | the id |
| filter, slice, projection, struct | the input's | the input's |
| `flatten` | (outer id, inner id) | (outer place, inner place) |
| `group` | the key | its first member's place |
| a group's `value` | the member's id | the member's place |
| a match, a link's rows | the target row's id | the target row's place |
| `sort` | the input's id | (sort key, input place) |
| `distinct` | the element | its first occurrence's place |
| `union_all(a, b)` | (0 or 1, id) | (0 or 1, place) |
| `recurse` and anything recomputed | the key, or the index | the index |

### A value with ids, and a change to it

```rust
/// A value whose lists know their elements' ids. A plain value's lists have indexes as ids.
pub enum Held { Value(Value), Struct(Arc<[Held]>), List(Rows) }
/// Elements by place, found by id. Persistent: a copy is O(1) and shares what did not change.
pub struct Rows { … }

pub enum Change {
    Set(Held),                                // replaced: a primitive, a null, a whole
    Struct(Vec<(u32, Change)>),               // the fields that changed
    Object(Vec<(Arc<str>, Option<Change>)>),  // the keys of a dynamic object that changed; None: removed
    List(ListChange),                         // by id, in id order
}
pub enum Entry {
    Insert { place: Option<Key>, value: Held },          // no place: the id
    Update { place: Option<Key>, change: Option<Change> }, // moved, changed or both
    Remove,
}
```

No change is `None`, never an empty node.

| Type | Its changes |
| --- | --- |
| primitive | `Set` |
| struct | per field |
| list | per id; nested lists are entries in entries |
| optional | `Set` to and from null; inside, the type's own |
| `dynamic` | `Set`, or per key of an object |
| link | none: a link is not part of the value. A change of its target's rows is a change of that source, and the plan's `LinkNode` makes of it a change of what was read |

**Laws**, each a property test: `apply(v, none) = v`; `apply(apply(v, a), b) = apply(v, a.then(b))`;
`then` is associative; `apply(apply(v, a), a.inverse(v)) = v`; `apply(v, diff(v, w)) = w`. A change
is invertible only with the value it was applied to: a `Remove` does not say what it removed.
A change's size is that of what it touches.

## 4. Keeping a query current (`nql::maintain`)

### A step

A step takes a change of each source and gives the change of the result. Nodes run in id order,
as in the executor, each making its change from its inputs' changes. Like `apply_per_row`, one
walk goes down the axes of the enclosing context `K`, but only along the ids that changed, and
calls the node's rule once per touched row of `K`:

```rust
trait Rule {
    /// A row of `K` that is new: the node's value there. Keeps what later changes need.
    fn insert(&self, at: &Key, inputs: &[&Held], state: &mut State) -> Held;
    /// A row of `K` whose inputs changed.
    fn update(&self, at: &Key, inputs: &[Option<&Change>], look: &Lookup, state: &mut State) -> Option<Change>;
    /// A row of `K` that is gone: drops what was kept for it.
    fn remove(&self, at: &Key, look: &Lookup, state: &mut State);
}
```

`Lookup::get(node, path, Before | After)` gives any node's value at a path: from what it keeps,
or computed from its inputs. `Before` and `After` are both whole and consistent, since every
table is a persistent map whose old version stays until the step ends. A field is asked for by
name, so a struct is not built to read one of its fields.

### What each node does

| Node | With a change | Keeps | Looks up |
| --- | --- | --- | --- |
| `Scan`, a table of a database | gives the source's change | the rows' looked-up fields, if any | |
| `FieldAccess`, `Struct`, `Projection` | per field, entry by entry | nothing | null input: the value |
| `Function`, `Cast`, `Coalesce`, … | the touched rows again | nothing | operands that did not change |
| `Lift` | the producer's change under every donor row; a new donor row gets the producer | nothing | the producer; the donor's ids |
| `Filter` | in, out or through, per row | nothing | the predicate before; a row that comes in |
| `GroupBy` | per member: in, out, from group to group | members by (key, place) | the member's key before; a row that moves |
| `Aggregate` `count`, `sum`, `avg`, `any`, `all` | adds and subtracts | the sum and the counts of present, null and error elements | the element before |
| `min`, `max` | the ends | the elements in order; over a list that only grows, the end | the element before |
| `Match` (new), relational `Link` | per row on either side, through the other's index | target rows by key; donor rows by key | the keys before; the rows that match |
| `Flatten` | prefixes ids | nothing | the ids of an outer row that goes |
| `sort` | gives places | nothing | the key before |
| `[a:b]`, `[i]` | what crosses the ends | the ids in order; over a list that only grows, the first `b` | rows that come in |
| `distinct`, `union` | the first and the last of equals | the elements in order | |
| anything else | computed again for the touched row of `K`, and compared | nothing | its inputs |

The last line makes every query work from the first day; the others make it cheap. The rules in
full, corrected by a review ([engine-review.md](streaming-research/engine-review.md)), are in
[STREAMING_ENGINE.md](STREAMING_ENGINE.md).

`Match`: `target`'s rows whose `target_key` equals `donor_key`, per donor row: what the filter
in `customers.{me: id, theirs: orders[customer_id = me]}` means. Built from a `Filter` over a `Lift` when a
conjunct is an equality between something of the row and something of the donor; the rest of the
predicate stays a filter. The batch executor runs it with a hash table, so one-shot queries gain
too.

### What the analysis finds

For each node and axis: do rows only come at the end, come anywhere, go, move, change inside?
From that: who looks what up, so which source rows and fields are kept; which tables grow with
the data, with the groups, or not at all. From the sources' event time and functions declared
monotone: when each list is **closed** (no row can come or go) and each row **final** (nothing of it can
change), as an expression over the watermarks.

```
$ nq explain --follow per_minute
clicks      rows only come; kept: nothing
group       by {url, minute}: one entry per group; final when the watermark of clicks passes minute + 1 minute
count       one number per group
result      rows come and change; each row is final 30 s after its minute ends
keeps       one row per url and open minute
```

### Time

`event_time` and `lateness` are options of any source of rows. The **watermark** is the latest
event time seen less the lateness (per partition; the least of them). A row whose event time is
before its own partition's watermark is late: it is not part of the source (in a single run neither, so
both agree), is counted, and goes to `late:` where the source names one. A long lateness delays only final
rows, never current ones. `idle: 1m` lets a quiet partition's watermark follow the clock; `max_ahead: 1h` sets aside rows
stamped in the future; `unique: id` leaves out rows delivered twice. The clock itself is a source,
`now: {package: clock, every: 1s}`: a query still reads nothing but its sources. Lateness is refused where rows can change. So the meaning stays "the query over the source's rows", whatever windows
the query uses.

`final: true` on a view gives its rows only once they are final, each once, and drops what was kept
for them. It is refused, naming the list that never closes, before anything runs.

## 5. The package API

The heart of it; the methods with a default that say more (how far behind, what a server keeps per reader, a commit's time) are in
`crates/nql/src/package/{feed,replica,state}.rs`.

```rust
/// On `Reader`: where the changes of its rows come from; None: they are read once.
fn feed(&self) -> Option<Feed> { None }

pub struct Feed { pub log: Arc<dyn Log>, pub table: String, pub names: Names, pub grows: bool, pub appends: bool }
/// What names a row: an offset the log gives, a primary key, or the row itself.
pub enum Names { Given, Fields(Vec<String>), Whole }

/// One log: a replication slot, a file, a topic. Several readers may share it, and a
/// transaction over several tables is then one step.
pub trait Log: Send + Sync {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>>;
    fn describe(&self) -> String;
}
pub trait Commits: Send {
    /// What there is now, waiting up to `wait` for something.
    fn next(&mut self, wait: Duration) -> Result<Commit>;
    fn watermark(&self) -> Option<Timestamp> { None }
    /// Everything up to here is stored by whoever needs it: the log may forget it.
    fn stored(&mut self, position: &Value) -> Result<()> { Ok(()) }
}
pub struct Commit { pub changes: Vec<(usize, TableChange)>, pub position: Option<Value>, … }

/// On `Package`: a place a value is kept, a table, a file, a topic.
pub trait Replica: Send {
    /// What it already holds, by the positions of its last commit.
    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>>;
    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()>;
    /// The change and the positions it brings the value up to, both or neither.
    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()>;
    fn finish(&mut self) -> Result<Written>;
}

/// The state of a view: entries of `{node, key, value}`. Any `Replica` that can be read back is one.
pub trait StateStore: Send {
    fn load(&mut self) -> Result<Vec<Stored>>;
    fn commit(&mut self, changes: Vec<Entry>) -> Result<()>;
}
```

- A position is an opaque NQL value: `{"0": 1234, "1": 98}` for a topic, a byte offset, an LSN.
- A package with only a `Writer` still takes a view: the whole result is written again at most
  every so often.
- **State and restart.** What the rules keep is one flat keyed list, `list(struct(node: text, key: bytes, value: bytes))`, so
  any package that can keep and read a keyed list can hold it. At most every `every:`, the changes since the last time are
  composed and written in this order: (1) the state's own changes, with that composed change and the positions, in one commit;
  (2) the change to the view's place, with the same positions; (3) the logs are told they may forget. The state is
  thus never behind the place. Started again, the place is either at the state's positions, or at the ones before: then the
  change kept in the state is given again. That is exactly-once without a two-phase commit, and without the logs having to cut
  their commits the same way twice. A place at any other position is set anew from the whole value.
- The state names the plan it belongs to. Another query, or other facts of its sources, is refused with what would have to be read
  again; `--rebuild` does it.

## 6. Changes on the wire

Lines of JSON: a header with the type and the stream's id, the value, then numbered changes with the positions that moved. Package
`changes`: `-o view.changes` writes it, reading it gives the value and follows it, `raw: true` reads the
changes themselves as a list. A columnar form for large batches is designed, not built. Debezium's and
Kafka's forms are options of the Kafka package. The research behind the format:
[streaming-research/changes.md](streaming-research/changes.md).

## 7. Work

1. **Research** (Opus) and a probe of what runs here. In parallel.
2. **Change** (`nql::change`): keys, held values, changes, the laws.
3. **Maintain**: steps, lookups, the rules, `Match`; the property test over the corpus and
   generated queries.
4. **Feeds and replicas**: the API; NDJSON; the `changes` package; `nq --follow` on any query.
   *First report.*
5. In parallel: the analysis and `explain`; time and `final`; Postgres in and out; Kafka; SQLite as a
   replica and as state; `nq run`, views and state; lineage (`nq why`).
6. **Measure**: work against the size of the change; memory; the initial load against the executor.
7. **Pages**, the demo with two processes killed and restarted, reviews per area until clean, the
   final report.
