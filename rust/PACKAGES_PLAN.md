# Packages spike: plan

What this spike answers: what should NQL's package API look like, and how does
the whole thing feel to use? Decisions are numbered in
[PACKAGES_SPIKE.md](PACKAGES_SPIKE.md) (D1, D2, …); this file is the design and
the split of the work.

## 1. What we want to write

### A user

```sh
nq 'it[level::text = "error"].{ts, msg}' app.ndjson       # one input is `it`; JSON is dynamic
nq 'commits[:5].{sha, summary, files: count(changes)}' . # a git repository
nq 'customers.{name, spent: sum(orders.total)}' postgres://localhost/shop
nq 'group(it, by: {region}, into: {n: count(it)})' sales.parquet -o by_region.parquet
nq 'repo.commits.{sha, deploy: shop.deploys[commit = sha]}'   # names from nq.yaml
```

```yaml
# nq.yaml
sources:
  shop:   postgres://${PGUSER}@localhost/shop     # a location, or the long form:
  repo:   {package: git, path: .}
  events: {package: json, path: "logs/app.ndjson", type: "list(struct(id: int, user: dynamic))"}
links:                                            # a relation the source does not declare
  repo.commits.deploys: {to: shop.deploys, on: {sha: commit}}
queries:
  big_orders: shop.orders[total > 100]
sinks:
  report: {package: parquet, path: out/report.parquet}
```

### An author of a file format

```rust
pub struct Csv;

impl Package for Csv {
    fn manifest(&self) -> Manifest {
        Manifest::new("csv", "Comma-separated files").extensions(&["csv", "tsv"])
    }
    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        let CsvOptions { path, header } = options.parse()?;
        let columns = read_header(&path, header)?;
        Ok(Source::new(list(record(columns)), CsvReader { path }))
    }
    fn create(&self, options: Options) -> Result<Box<dyn Writer>> { … }
}
```

### An author of a graph (git)

```rust
let commit = types.record("commit", |commit| vec![
    field("sha", text()),
    field("summary", text()),
    field("author", record(vec![field("name", text()), field("email", text()), field("time", timestamp())])),
    link("parents", list(commit.clone()), &["sha"], ParentsReader(repo.clone())),
    link("changes", list(change.clone()), &["sha"], ChangesReader(repo.clone())),
]);
```

`ParentsReader::read` is given the shas of *all* the commits the query needs
parents of, and gives one list per sha.

### An author embedding NQL in Rust

```rust
#[derive(Nql)] struct Order { id: u64, customer: String, total: f64 }
#[derive(Nql)] struct Spent { customer: String, total: f64 }

let mut nql = Session::new().with(nql_rust::package());
nql.bind("orders", nql_rust::rows(&orders))?;
let top: Vec<Spent> = nql_rust::query(&nql, "group(orders, by: {customer}).{customer, total: sum(value.total)}")?;
```

## 2. The ideas

1. **All data comes in through one interface, `Reader`: given keys, one value
   per key.** A catalog entry is read with one empty key. A link (below) is
   read with the values of some fields of its row. A package is types,
   functions and readers.
2. **A link is a field that is read only where a query names it.** It is
   declared on a struct type with the fields it needs and a `Reader`.
   `commits.parents` is a link from `commit` to `list(commit)`;
   `orders.customer` one from a foreign key. The *plan* holds the read (a
   `LinkNode`), so no value is lazy: a value stays plain data that can be
   written to a file or moved into Arrow. `*` and a query's output leave links
   out, as `select *` does not follow a foreign key.
3. **Reading in bulk comes for free.** The executor evaluates a node for all its
   rows at once, so a `LinkNode` reads all its keys in one call:
   `customers.{name, n: count(orders)}` is two SQL queries, never N + 1.
4. **A type is a domain (which values) and a storage (how they are held).** The
   conversions between two packages' types follow from their domains, so no
   package declares conversions to any other package: where every value of `a`
   is in `b`, the conversion is implicit; where only some are, it is explicit
   (`::`) and checked per value; where none are, there is none. `postgres.numeric`
   to `rust.u64` is explicit because the domain is narrower.
5. **A literal is a domain of one value.** So `price * 0.9` works for a
   `numeric`, and `age = 41` for a `u8`: the literal takes the other side's type
   when that type holds it.
6. **Functions are declared on families of domains** (`integer`, `number`,
   `text`, `ordered`, …), so `sum` works on `postgres.numeric` without the
   package saying so. A package adds functions of its own types.
7. **The planner asks, the reader answers.** After the plan is built, a pass
   offers each read what the plan does with it (the fields used, a filter, an
   order, a limit, an aggregate), and the reader says what it takes. What it
   does not take stays in the plan. The in-memory executor runs everything, so
   pushing down is only ever an optimization.
8. **Configuration, not syntax.** Where data is, its options, relations between
   sources and named queries are in `nq.yaml` or on the command line. The
   language gets no `FROM 'file'`, no `CREATE`, no `COPY`.

## 3. Types: domain and storage

```rust
/// A primitive type. Compared by its qualified name.
pub struct PrimitiveType(Arc<PrimitiveDecl>);

pub struct PrimitiveDecl {
    /// None for the standard types (`int`); `Some("postgres")` for a package's.
    pub package: Option<Arc<str>>,
    /// `int4`, `numeric(10,2)`.
    pub name: Arc<str>,
    pub domain: Domain,
    pub storage: Storage,
    /// The type that arithmetic and sums of this type are done in: `int8` for
    /// `int4`, `numeric` for `numeric(10,2)`; None: this type.
    pub widens_to: Option<PrimitiveType>,
}

pub enum Domain {
    Bool, Type, Dynamic,
    Integer { min: i128, max: i128 },
    /// Numbers with at most `precision` digits, `scale` of them after the point.
    Decimal { precision: Option<u32>, scale: Option<u32> },
    Float { bits: u8 },                      // 32 or 64; NaN and infinities included
    Text { max_chars: Option<u32> },
    Bytes { max_len: Option<u32> },
    Date,
    Timestamp { zoned: bool, digits: u8 },   // digits of a second kept: 0..=9
    /// One of these texts: a Postgres enum.
    OneOf(Arc<[Arc<str>]>),
    /// Values only their package understands, compared as text: `uuid`, `inet`.
    Opaque(Arc<str>),
}

/// How many bytes and which form: what a columnar executor, or a Parquet file, stores.
pub enum Storage { Bool, Int { bytes: u8 }, UInt { bytes: u8 }, Float { bytes: u8 },
    Decimal { bytes: u8 }, Utf8, Bytes, FixedBytes(u32), Days, Instant, Dynamic }
```

`domain.rs` has one function, `relation(from, to) -> Always | Sometimes | Never`,
and one conversion, `convert(value, from, to) -> Result<Value, String>`:

| From → to | Relation |
| --- | --- |
| integer → integer, decimal | Always when the bounds fit, else Sometimes |
| integer, decimal → float | Always when every value is exact (an `i32` in an f64); otherwise Sometimes, and rounds to the nearest: the one conversion that may change a value |
| float → integer, decimal; decimal → integer or narrower decimal | Sometimes: the value must be exactly in the target; NaN and infinities fail. A float is taken as its shortest decimal, so `0.1` is 0.1 |
| text → text, bytes → bytes, one-of → text | Always when it fits, else Sometimes |
| text → anything but bytes | Sometimes, explicit: read from its text form |
| anything scalar → text | explicit, never fails: its text form (`Sometimes` for the implicit rule) |
| date ↔ timestamp, naive ↔ zoned | explicit: midnight; UTC |
| anything → dynamic | Always |
| dynamic → anything | Sometimes: from the value's natural type |

The std conversions the Python reference declares keep their behaviour (`int` to
`float` is implicit although it rounds; `float` to `int` and so on).
`TypeCatalog::conversion` looks at declared conversions first, then the domains.

Every integer also converts to a float implicitly, as `int` does today. Two types
with the same domain (`rust.i64`, `postgres.int8`, `int`) convert both ways.
Arithmetic, `??` and list literals need one type for several: the first of the
operands' types, and of the types those widen to, that holds all of them; of
equals, a standard type. Two integers or decimals compare by value, whatever
their types. `dynamic` is never chosen as the common type except by `??`.
A constant (a literal, `-` of one, or arithmetic on constants) takes the other
side's type when that holds it, exactly: `price * (1 - 0.1)`.

### Values

`Value` stays a closed set of representations:

```rust
pub enum Value { Null, Bool(bool), Int(i64), Float(f64), Decimal(Decimal), Text(Arc<str>),
    Bytes(Arc<[u8]>), Date(i32 /* days */), Timestamp(Timestamp /* secs: i64, nanos: u32 */),
    Struct(Vec<Value>), List(Vec<Value>), Object(Arc<Object>), Type(Arc<TypeValue>), Error(Arc<str>) }
```

- An integer type whose domain fits `i64` holds `Int`; a wider one (`u64`, `i128`)
  holds `Decimal` with scale 0. `Decimal` is an `i128` coefficient and a scale: 38 digits.
- A `dynamic` value is any `Value` whose structs are `Object` (keys and values in
  order), so it describes itself; its natural type follows from the variant.
- The std `timestamp` holds `Text` in the test catalogs today; packages'
  timestamps and the std one hold `Timestamp` from here on (the corpus reader converts).

## 4. Named struct types and links

```rust
pub struct StructType { name: Option<Arc<str>>, fields: Arc<OnceLock<Vec<FieldDef>>> }
pub struct FieldDef { pub name: String, pub ty: NqlType, pub link: Option<Arc<Link>> }
pub struct Link { pub on: Vec<String>, pub reader: Arc<dyn Reader> }
```

- A struct type may mention itself, through a link only. The name is for display:
  types are compared by their stored fields, and nothing but a link's read enters
  a link, so every walk over a type ends. A common type keeps a link when all
  sides have the same one.
- A struct *value* holds the stored fields only. `stored_fields()` gives them with
  their positions; everything that pairs values with fields uses it.
- Reading a link builds `NodeKind::Link { producer, field, request }`, with the
  type a `FieldAccess` would have, one node per producer and field. The lists it
  adds get fresh alignments: two reads of `parents`, of two different commits,
  are not the same rows.
- `*`, `group`'s default key, and output: stored fields. An operation that drops a
  field a link needs (`group`'s `value`) drops the link.
- Executing a `Link`: collect the key of every present row across all list
  levels, once each; one `read`; put each value in its place. A null row gives null.

## 5. The package API

In `nql::package`:

```rust
pub trait Package: Send + Sync {
    fn manifest(&self) -> Manifest;                      // name, summary, schemes, extensions, option docs
    fn types(&self) -> Vec<PrimitiveType> { vec![] }     // `postgres.int4` in a query
    fn type_named(&self, text: &str) -> Option<PrimitiveType>   // `numeric(10,2)`, for nq.yaml
    fn functions(&self) -> Vec<Function> { vec![] }
    /// An instance: a file, a connection. Reads what it needs for the type.
    fn open(&self, options: Options, context: &Context) -> Result<Source, PackageError>;
    /// Somewhere to write a query's result to.
    fn create(&self, options: Options) -> Result<Box<dyn Writer>, PackageError> { not supported }
}

/// A typed value that is read when a query needs it. `list(T)`: any number of
/// rows; any other type: one row, the value itself.
pub struct Source { pub ty: NqlType, pub reader: Arc<dyn Reader> }

pub trait Reader: Send + Sync {
    /// The rows of every key, in batches; each row says which key it is of.
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches, PackageError>;
    /// Whether this reader does `request` itself: exactly, or giving at
    /// least the rows asked for (the plan then keeps its own filter), or not.
    fn accept(&self, request: &Request) -> Accept { Accept::No }
    /// One line for the plan: the SQL, the file.
    fn describe(&self, request: &Request) -> String;
}

/// What a read does beyond giving every row whole, in this order, per key.
pub struct Request {
    pub by: Vec<String>,                 // the fields a key holds the values of
    pub filter: Vec<RowExpr>,            // all must hold
    pub order: Vec<(RowExpr, Direction)>,
    pub limit: Option<Limit>,            // skip, take
    pub aggregate: Option<Vec<(Arc<str>, RowExpr)>>,  // one row of aggregates per key
    pub fields: Option<Vec<String>>,     // the stored fields used; others may be null
}
/// An expression over one row, made from the plan, in NQL's own function names.
pub enum RowExpr { Field(String), Literal(Value), Call(Arc<str>, Vec<RowExpr>) }   // each with its type

pub trait Writer {
    fn begin(&mut self, ty: &NqlType) -> Result<(), PackageError>;
    fn write(&mut self, rows: Vec<Value>) -> Result<(), PackageError>;
    fn finish(&mut self) -> Result<Written, PackageError>;
    fn abort(&mut self);                 // the query failed: leave nothing half-written
}
```

The author always yields rows. The session assembles them: a list for a
`list(T)`, one row for a to-one link (none: null, or an error where the type is
not optional). `Run` is one run of a query: whether it was cancelled, and a
place for a reader's snapshot, so two reads of one database in one query see
the same state.

A link is either

- **relational**: a target source and pairs of fields, `on: {customer_id: id}`.
  The reader is asked for rows `by: [id]`; where it does not accept that, the
  session reads it once and pairs the rows itself, so *any* two sources can be
  linked; or
- **computed**: a reader of its own, given the values of the `on` fields as keys
  (git's `parents`).

`Options` is a map (from YAML, a location such as `postgres://…`, or the command
line) that `parse::<T>()` reads into the package's own serde struct, reporting
unknown and missing options by name.

`nql::Session` owns the packages, the bound sources and the type and function
catalogs: `with(package)`, `open(name, package, options)`, `bind(name, source)`,
`prepare(query) -> Prepared` (the type, the plan, `explain()`), and
`Prepared::run()`, `Prepared::write_to(&mut dyn Writer)`.

**Type names.** A package's type is `postgres.numeric`, in a cast
`x::(postgres.numeric)`. Bare names are the configuration's to give:
`types: {money: "postgres.numeric(10,2)"}`.

### A push that cannot change a result

`accept` is offered only what the plan proves equal: functions on a list of
(function, domains) that cannot fail on any row and that mean the same in the
source. An SQL source leaves out text ordering (collations), division, and
arithmetic that may overflow; an aggregate over no rows is filled in by the
session. Every pushed form is tested against the in-memory executor on the same
data.

## 6. How the nice-to-haves fit

| Later | Plugs into | Tested here by |
| --- | --- | --- |
| Pushdown to Postgres | `accept` + `Request` per read; a whole subplan as a `Reader` over the plan for more | filter, fields, order, limit, `count`/`sum`, compiled to SQL by `nql-sql` for SQLite and Postgres |
| DataFusion or Arrow | A plan node subset is an engine's `Reader`; `Storage` gives the column layout | the Parquet package reads Arrow batches and prunes columns |
| Streaming reads | `Batches`, an iterator; a plan is run batch by batch where the first axis is only ever used pointwise, and through aggregates that declare `merge` | NDJSON larger than memory limits; `count`/`sum` over it |
| Incremental maintenance | the same analysis on a delta: pointwise nodes map deltas, `merge` folds them. Appends only; updates and deletes also need `retract` | `nq --follow` on a growing NDJSON file |
| Complex types | `Domain`, named structs and lists: no "unsupported column" fallback but `Opaque` | Postgres arrays, enums, jsonb; Parquet lists, structs, maps |

## 7. Crates

| Crate | Holds |
| --- | --- |
| `nql` | the language: core, std, exec, `package` (API, domains, session) |
| `nql-json` | JSON and NDJSON in and out, `dynamic` |
| `nql-arrow` | Arrow ↔ NQL values; Parquet in and out |
| `nql-sql` | what SQL sources share: relations to links, `Request` to SQL by dialect |
| `nql-sqlite`, `nql-postgres` | the two databases, in and out |
| `nql-git` | a repository, in only |
| `nql-rust`, `nql-rust-derive` | Rust types, rows in, results out |
| `nq` | the command line, the config file, `nq serve` (the Postgres wire protocol) |
| `nql-cli` | unchanged: the conformance harness |

## 8. Work

1. **Core port** (one coder): current `main` + casts, conformance. Running.
2. **Package core** (after the port's types land): domains and values; named structs and
   links; `Reader`, `Session`; generic functions and literals.
3. **First thin path**: `nq` reads NDJSON, writes Parquet. First report.
4. **Breadth, in parallel**, one worktree each: json; arrow; sql + sqlite; postgres;
   git; rust; nq.
5. **Language**: `dynamic` steps and casts, struct targets, `sort`/`desc`, slices and
   indexing, text and time functions, `entries`, `recurse`.
6. **Probes**: pushdown, streaming, following, `nq serve`.
7. **Pages**: docs and tutorials, every example run by a test.
8. **Reviews** per area until a round finds nothing substantive; final report.
