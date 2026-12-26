# Packages spike

The report of the packages spike. The design is [PACKAGES_PLAN.md](PACKAGES_PLAN.md) with
[PACKAGES_LANGUAGE.md](PACKAGES_LANGUAGE.md) and [PACKAGES_NQ.md](PACKAGES_NQ.md); how to write a
package is in [PACKAGE_AUTHORS.md](PACKAGE_AUTHORS.md) and the tutorial
[Write a package](guide/tutorials/write-a-package.md). The branch starts from the Rust spike
([SPIKE.md](SPIKE.md)) and merges `explicit-casts` (763f9c6), and with it `main` at 421bec8.

## In short

- **`nq` queries a git repository, SQLite, Postgres, JSON, NDJSON, CSV, Parquet, Arrow and the file
  system,** several in one query, and writes to all of them but git and the file system. Relations are
  fields: no query needs a join that a foreign key already describes.
- **The package API is one interface for data, `Reader`: given keys, give rows.** A type's links
  (`commit.parents`, `orders.customer`) are readers too, read only where a query names them and for all
  rows at once. A package for a new source is one file ([`nql-fs`](crates/nql-fs/src/lib.rs)).
- **Types say what they hold and how it is stored,** and conversions between packages follow. No package
  knows another, and `numeric` to `u64` has to be written.
- **The same API serves the later goals:** pushdown to SQL is built and tested against evaluation in
  memory; DataFusion fits behind it unchanged; files stream; psql and psycopg can send NQL to
  `nq serve`.
- **The language needed changes,** most of all that filters and aggregates skip null. They are listed
  under [Recommended language changes](#recommended-language-changes).

## A tour

From `rust/`, `cargo build --release -p nq` and put `target/release` in `PATH`; then, in
`rust/examples`, `./make-project.sh` and `sqlite3 shop.db < shop.sql`.

```sh
nq 'commits[:5].{short, summary, files: count(changes)}' ../..
nq 'sort(group(flatten(commits.changes), by: {path}, into: {n: count(it)}), by: desc(n))[:10]' ../.. -t table
nq schema shop.db
nq 'customers.{name, spent: sum(flatten(orders.order_items.(quantity * product.price)))}' shop.db
nq explain 'orders[status = "paid"].{id, who: customer.name}' shop.db
nq 'it[level::text = "error"].{ts, msg}' app.ndjson
nq 'group(it, by: {region}, into: {units: sum(units)})' sales.parquet -o by_region.csv
nq 'recurse(it, f => f.entries)[extension = "rs"].path' fs:../crates/nq
nq 'releases'                                       # a query named in nq.yaml, over git and JSON
nq serve shop.db --listen 127.0.0.1:5433 &          # then: psql -h localhost -p 5433 -c 'customers.{name}'
```

The Docs and Tutorials pages of the site (`rust/guide/`) go through all of it; a test runs every
example.

## The package API

The whole of it for a package that reads (from [`nql-fs`](crates/nql-fs/src/lib.rs), shortened):

```rust
impl Package for Fs {
    fn manifest(&self) -> Manifest {
        Manifest::new("fs", "A directory: its files, their text and lines").schemes(&["fs"])
    }
    fn open(&self, options: Options, _: &Context) -> Result<Source> {
        let root = /* from the options, read into the package's own struct */;
        Ok(Source::value(file_type(&root), row(&root)?))
    }
}

// The type: stored fields, then links, which may lead back to the type itself.
let file = record("file", vec![field("name", text), field("path", text), field("size", int), …]);
file.link("entries", list(file.ty()), &["path"], FileReader { … });
file.link("text", optional(text), &["path"], FileReader { … });

impl Reader for FileReader {
    /// The rows of every key: all the files a query asks about, at once.
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> { … }
    /// Whether it does `request` (fields, filter, order, limit, aggregate) itself.
    fn accept(&self, request: &Request) -> Accept { … }
    fn describe(&self, request: &Request) -> String { … }
}
```

| Piece | What it is |
| --- | --- |
| `Package` | static: a manifest, types, functions; `open` gives a `Source`, `create` a `Writer` |
| `Source` | a type and a `Reader` |
| `Reader` | keys in, rows out, each row with its key's index; the one way data comes in |
| `record`, `link`, `relate` | a struct type with links: computed by a reader, or relational (rows of another source whose fields match) |
| `Request`, `Accept` | what the planner asks a read to do itself, and the answer: exactly, at least, no |
| `PrimitiveType` with `Domain` and `Storage` | which values a type has, how they are held; conversions and operators follow |
| `Writer` | `begin(type)`, `write(rows)`, `finish` or `abort` |
| `Session` | the host's side: packages, sources, named queries, relations between sources; prepares and runs |

## Decisions

For the owner to confirm, one by one. Each records what was open, the options, the choice and
why. Only D12 is the owner's own.

**D1. How a package gives data.** Options: a table scan API with a method per
operator (DataFusion, Trino); a lazy value per row (an object that loads its
fields); one interface that gives a value per key. Chosen: the last
(`Reader`), used for whole sources and for links alike. One thing to learn, and
the executor's bulk evaluation turns every link into one batched read. Depends
on it: every package.

**D2. Where laziness lives.** Options: in values (thunks); in the plan. Chosen:
the plan (`LinkNode`). Values stay plain data, a read shows in the plan and can
be optimized, and a recursive type (`commit.parents`) needs no infinite value.

**D3. What `*` and output do with links.** Options: follow one level; show the
key; leave them out. Chosen: leave them out; a link is read only where a query
names it. Following them would load the database for `customers`.

**D4. How conversions between packages are declared.** Options: each pair
(N × M); through a common type; derived from what the types hold. Chosen:
derived from domains. Implicit where every value fits, explicit and checked
otherwise. `numeric` to `u64` is explicit without anyone declaring it.

**D5. Casts between numbers never change a value, except to a float.** So
`1.25::numeric(3,1)` fails where Postgres rounds. It follows `casts.md`, where
`0.5::int` fails.

**D6. Literals.** Agreed in the packages discussion: resolved by context.
Chosen mechanism: a literal is a domain of one value and takes the type of the
other operand when that type holds it; a text literal also becomes a date,
timestamp, enum or uuid where one is expected. Alone it is `int`, `float` or
`text`.

**D7. Arithmetic type.** `int4 + int4` could be `int4` (Postgres, may overflow),
or wider. Chosen: each type names the type it widens to, and arithmetic and
`sum` are done there: `int4 + int4` is `int8`. Narrowing back is an explicit
cast.

**D8. A cast and the errors its value holds** (open in the type catalog session:
(a) the cast fails on any error value its value holds; (b) only on one it
reads). Chosen: whatever the Python on `explicit-casts` does, so that
conformance holds; the recommendation stays with (b).

**D9. Naming package types in a query.** `x::postgres.numeric` parses as
`(x::postgres).numeric` (`casts.md`). Options: change the grammar; bare names;
parentheses. Chosen: `x::(postgres.numeric)`, and names the configuration gives
(`types: {money: "postgres.numeric(10,2)"}`). Bare package names were dropped in
review: Postgres has types called `name`, `date` and `path`, which would capture
fields of a dynamic value, and loading a second package would break a query.

**D10. What one unnamed input binds.** `it`; and when the input is one struct (a
database, a repository, a JSON object), its fields as names. A list binds only
`it` (and the file's name): were its fields names too,
`group(it, by: {region}).{region, t: sum(amount)}` would silently give the grand
total in every group.

**D11. `bang-is-a-cast` f8174dd left out.** It conflicts with `explicit-casts`,
which was built on the commit before it, and only polishes wording and an
internal helper.

**D12. A filter skips nulls** (decided by the owner for the spike, 2026-12-26: "let's make filters skip
nulls in the spike"). A condition may be `bool?`, and a row whose condition is null is not
kept, so `customers[email = "x"]` works on a nullable column. See
[Recommended language changes](#recommended-language-changes).

**D13. JSON without a schema is `dynamic`,** as decided for semi-structured
data; `infer: true` reads the file first and gives it a type, with `dynamic`
where rows disagree.

**D14. Types with links are compared by their stored fields,** not their names:
two databases may both have a `customers` with different columns.

**D15. A reader yields rows, each with the index of its key,** not a value per
key. It is what SQL and files give, it streams, and the session builds the lists.

**D16. `group` and links.** A field the key carries is dropped from `value`
(`group.md`); a link that needs it goes too. `by: {customer}` groups by a link's
row.

**D17. Which type two types share.** Of the operands' types, and the types those
widen to, the narrowest that all convert to implicitly; of equals a standard type,
then by name, so `a + b` and `b + a` have one type. Types with nothing in common
(`postgres.int8` and `rust.u64`, a decimal and a float) are an annotation error that says to
cast one.

**D18. Text and an enum or a date.** A text literal beside a date, a timestamp or
an enum becomes one: `placed_at >= "2026-01-01"`. One that is not a value of the type
is an annotation error, so `status = "shiped"` is caught.

**D19. Order.** One order per type, for `<`, `min`, `max` and `sort`: numbers by value, text by
code point, an enum as declared, `false` before `true`, null last. Types that only their package
understands (uuid, interval) have none: as text, `"PT10S"` comes before `"PT9S"`.

**D20. `[e]` is an index** when `e` is an integer that reads nothing of the element, and
otherwise a filter. Out of range gives null, so `xs[0]` is optional. Negative
indexes and slices are Python's.

**D21. `distinct`, `union`, `union_all` are functions.** `union.md` has infix `T union S`; as
functions they need no new syntax. `distinct` because `group` takes only structs.

**D22. `recurse` runs its step once per level for the whole frontier,** so a link in
the step is one read per level. Breadth first only; `traversal:` is not built.

**D23. A dangling link.** `orders.customer` where no customer has that key: the link's type
decides. A foreign key the database enforces gives an error value,
`no 'customer' for customer_id = 7`; a link from the configuration is optional and gives null.

**D24. Names of links from foreign keys.** `customer_id` gives `orders.customer`; the other way
is the referencing table's name, `customers.orders`, or `messages_by_sender` where
several keys lead there or the table refers to itself.

**D25. SQLite's dates and booleans are dates and booleans.** SQLite stores text and integers and
declares a column `DATE`; the package reads what was declared, and a value that is
not one is an error value in its place.

**D26. JSON lines without a type are `list(dynamic)`,** and a line that is `null` an error value.
Lines are read as a stream, so a null line cannot be excluded beforehand; with
`list(dynamic?)`, which would say so, `avg` and `group` over any log file were refused.
`type: "dynamic?"` reads null lines as null.

**D27. `dynamic` is the language's, not the json package's.** Steps over it are part of the
language, and Postgres's `jsonb` needs the same type.

**D28. Pushing down a filter needs every condition expressible,** or none is pushed: a condition
left behind might have failed on a row that the others drop.

**D29. A table is read in the order of its primary key** when a query asks for no order (SQLite
without one: by rowid). A database promises none, and the order then depends on which index it
picks, so `customers[0]` changed with the fields a query used. Costs an index scan.

**D30. A package's types are the same when their names and domains are.** Two databases may
each have an enum `mood` with different values.

**D31. CSV numbers with a point are decimals,** as written, not floats. Empty is null, so an empty
text does not survive a round trip through CSV.

**D32. One common-type rule** for operators, `??`, list literals, `union` and `recurse`, structs field by
field included.

**D33. A literal written with a point never becomes an integer.** `id * 1.0` is a float, whatever
type `id` has. (`quantity * 2.0` was an `int8`, and `quantity * 2.5` a float.)

**D34. `[0]` and slices work on a `dynamic` value,** as its other steps do: `orders[0]` on a JSON
object is the first of its orders, null where it is not an array.

**D35. Equal `dynamic` values** for `group` and `distinct`: numbers by value, so `1` and `1.0` are
one; a field that is null and one that is missing are the same, as "one null" says.

**D36. Comparing needs what converting needs.** A naive and a zoned timestamp, or a date and
a timestamp, are compared after a cast, not silently as UTC. A literal still takes the
other side's type.

**D37. An opaque type checks its texts,** and gives them one form: `"garbage"::(postgres.uuid)` fails, and
an uppercase uuid equals the lowercase one.

**D38. Descending puts null first,** as the sort design settled: `desc` reverses the whole order.

## Recommended language changes

Where the spike departs from what `main` does or specifies, on purpose. The owner allowed such
changes without asking, to be listed here.

| Change | `main` today | The spike | Why | What is lost |
| --- | --- | --- | --- | --- |
| **Filters skip nulls** | `customers[email = "x"]` with `email: text?` is an annotation error (`filter.md`) | the condition may be `bool?`; null drops the row | nearly every database column is nullable, and this met every user in the first minutes; steps already skip null | a missing value no longer has to be thought about where it is filtered: `[x != 1]` silently drops the rows without an `x` |
| **Aggregates skip nulls** | `sum(marks)` with `marks: list(int?)` is an annotation error | `sum avg min max any all` act on the elements that are present; `count` counts all | the same, and as SQL does | an average over few present values looks like any other; `count(xs[has_value(it)])` says how many |
| **`sort` by a value** | planned with `by: {…}` only | `by: desc(price)`; a struct for several keys | a single key needed a made-up name, `by: {p: desc(price)}` | nothing; `group` keeps the struct, whose fields become columns |
| **Index and slice on `dynamic`** | not decided | `orders[0]` looks inside an array as other steps do | the first thing someone coming from jq types | nothing |
| **A literal with a point is never an integer** | `n * 1.0` is a float | the same for every package's types | the type must not depend on the digits after the point | `quantity * 2.0` is a float where an integer could have held it |
| **One order for each type** | `<` on numbers only | text, dates, bools and enums too, in the order `sort` uses | `min(orders.placed_at)`, `name < "M"` | nothing |
| **A type name first in a cast's target** | a field hides the type: `{int: 1}.(2.0::int)` casts to the field, and `sales.(date::date)` with a column `date` fails (`casts.md`) | standard types, package namespaces and aliases resolve first, then the scope | tables have columns called `date`, `text` and `timestamp` everywhere | a field or binder cannot name the target of a cast when a type has its name |
| **One common type for the reference's types too** | `[1, 2.5]` is an annotation error | `list(float)`, as `1 + 2.5` is a float; structs field by field, for `??`, `union` and `recurse` too | one rule wherever values meet | a list with an int and a float no longer says that they differ |
| **A field path is named by its last step** | `{author.name}` is an error: "a field path `a.b` implies no name" (`structs.md`) | the field is `name`; so are `a.b.c`, `a.b[p]`, `a.b.{…}`, `a.b!` and a cast of a path; two fields of one name are a duplicate-field error that shows both | `commit.{short, author.name}` is what a newcomer writes, and `name: author.name` said it twice | the name `name` alone says less than `author_name` would; a clash is found only when the second path is added |

## Suggested, not done

Each would be a change the owner has not made. They are recorded here, not implemented.

### Comparing a dynamic value with a literal casts it

The owner decided on "navigate, then cast" for dynamic values, so this is only a suggestion.

```
it[status = 500]                            -- today: operator '=' takes no dynamic value
it[status::int = 500]                       -- today: cannot cast null to int, where a row has none
it[status::?int = 500]                      -- what has to be written
group(it, by: {level}, into: {n: count(it)}) -- today: function 'group' takes no dynamic value
```

Suggested: a comparison of a dynamic value with a literal casts the value to the literal's
type, giving null where it does not fit or is not there; and `group` and `count` act on a
dynamic list, by the keys its objects hold.

Gained: the first query anyone writes on a log works, without knowing a cast. Lost: a row
whose `status` is the text `"500"` or is missing is dropped with no word, where today the
query asks what was meant; `=` would convert where nothing else does.

### Other things met in use

| Missing | Written today |
| --- | --- |
| Subtracting two timestamps | `seconds_between(a, b)` |
| `x in ["a", "b"]` | `x = "a" or x = "b"` |
| A `null` literal | `has_value(x)` to test for it; no way to write one |
| A conditional (`if … then … else`) | `??`, and filters |
| A filter after `.{…}` that applies to the list | `(xs.{…})[p]` |
| Any text in backticks is a name (`` it.`order id` ``, `` {`2x`: 1} ``); a doubled backtick is a backtick, and an empty name is an error | A name is an ASCII word; a column such as `order id` or a JSON key `+1` cannot be written | Backticks wherever a name may stand, never a keyword; what writes a name in NQL's syntax adds them where needed | A tool that queries anything meets names it did not choose | The backtick is no longer free for other syntax |

## The nice-to-haves, tested

Each plugs into an interface that exists; what was tried says how far that holds.

| Goal | Built and tested | What it plugs into |
| --- | --- | --- |
| Pushdown to a database | fields, filters, order, limits (per key too), aggregates to SQLite and Postgres; every pushed form compared with evaluation in memory over generated requests | `accept` and `Request` |
| Reading as a stream | JSON lines, Parquet, tables from a cursor; a final aggregate or `group` folds batch by batch; `it[:2]` stops reading; 200 MB of JSON lines in 7 MB of memory | `Batches` |
| Following a source | `nq --follow` on a growing JSON lines file. Appends only: updates and deletes would need changes as rows, and aggregates that can take a value back | `Batches` that do not end |
| Complex types | Postgres arrays, enums, composites, domains, `jsonb`; Parquet lists, structs, maps, dictionaries; the rest as text of an opaque type | `Domain`, records and lists |
| Other clients | `nq serve`: psql, psycopg, HTTP | `Session` |
| Another engine | DataFusion, below | `Reader`; later an engine that takes subplans |

A join across sources, `commits.(c => {c.sha, live: deploys[sha = c.sha]})`, is read by key or hashed: 10,000 by
10,000 rows take 126 ms in memory and 43 ms by key from SQLite.

### Performance: DataFusion behind a `Reader`

`probes/nql-datafusion` answers a `Request` with DataFusion 56, over the same Arrow batches as
the Parquet package. **The package API needed no change.** 5M rows of 6 columns in Parquet, release
build, on a loaded 4-core machine, so ranges:

| Query | NQL in memory | NQL with DataFusion | DataFusion alone | duckdb alone |
| --- | --- | --- | --- | --- |
| `sum` | 1.4–1.7 s | 10–35 ms | 10–20 ms | 17–26 ms |
| a filtered `count` | 2.6–3.1 s | 10–30 ms | 11–31 ms | 27–45 ms |
| two filtered columns, 45k rows | 2.3–2.9 s | 120–305 ms | 69–190 ms | 127–160 ms |
| top 10 | 14–21 s | 92 ms (one run) | 62–222 ms | 107–139 ms |
| `group` with aggregates, written by hand as one subplan | 5.5–6.5 s | 133–228 ms | | |

616 generated and hand-written queries equal the in-memory results. Getting there took work that a
plain port would miss: NaN and -0.0 in comparisons, integer sums that wrap, and file order, which
NQL's stable sort shows.

What one `Request` cannot say (joins of links, `group`, nested lists) needs one more interface, which
can be added without changing the others: a reader names its *engine*, and the planner offers an
engine a small relational tree lowered from the LQP. Returning large nested results gains little
(2–3×) while values are row by row; `Batch` is opaque so that it can hold columns later.

What does not map: git's computed links, steps over `dynamic`, `recurse`, and anything that can give
an error value for one row.

## What writing the packages taught about the API

Collected from each package's author as it was written.

**git.** Easy: records with links to themselves, keyed batches, pruning fields.
Awkward: a type that links to itself is a reference cycle, so each `open` leaks
its types and handles (the source should own the links); an optional list link
cannot tell null from empty; `accept` gives one verdict for a whole request.
libgit2's rename detection differs from git's in 4 of 400 commits, so git's was ported.

**JSON, CSV, Rust.** Easy: options read into the package's own struct with
unknown names refused; streams are iterators; `testing::read` checks every row
against its type. Asked for, and added to the API: what the session knows
(`Context`), a file written beside its target and renamed (`AtomicFile`), keys that hash
(`ValueKey`), a cancelled read that is an error.

**Arrow and Parquet.** The mapping by domain and storage writes any package's
types: a `postgres.numeric(10,2)` is a `Decimal128(10,2)` with no code that knows
both. Asked for: a verdict per part of a request; an order that a type may lack,
as text order is wrong for durations (added: opaque types have none).

**SQLite and Postgres.** Foreign keys as links needed no new API. Half the
work is saying no: what SQL and NQL compute differently (NaN, collations, `char(n)`,
overflow, division by zero, SQLite's typing) is refused, and a differential test
over generated requests decides. Asked for: state that lives as long as a run (one
snapshot for all reads of a query), and links that do not keep their target alive.

## What the reviews found

Three independent reviews (the language; the packages; the session, `nq` and the server), then a fourth of
what their fixes changed, and one of the guide. Each ran thousands of generated queries and many by hand; the
last compared 420,000, with and without push-down and rewrites, whole and in batches. The first three found
about 40 bugs, the fourth seven, all of them narrow. They are fixed, each with a test, unless noted under
"Known gaps". No round has yet found nothing, so a real implementation should expect more. The kinds that
matter for it:

- **A pushed query that differs from the same query in memory.** Postgres enums compared as text, NaN,
  text that is not UTF-8, a filter that hides an error or raises one for a row another filter had dropped,
  a link that found different rows depending on which database held them. Only differential testing finds
  these; a package that pushes down needs it from its first day.
- **Quadratic plans that look innocent.** `xs.(x / sum(xs))` ran out of memory at 20,000 rows. A rewrite now
  moves what does not depend on the row below the lift; 200,000 rows take 0.6 s.
- **Shared state in the builder.** A trial build left dangling nodes; a named query reused syntax ids.
- **Files:** writing replaced a pipe, a symbolic link and a file's mode.
- **Secrets:** a location with a password was shown in error messages.

## Bugs found in existing code

- Python and the Rust core as ported: none in behaviour. One corpus query is listed twice (`single(ys)` in
  `test_optional`), which the conformance harness now accepts.
- CI: `.github/workflows/ci.yml` does not install the wasm target and `wasm-bindgen-cli` that the playground's
  build has needed since the Rust spike, and has no job for the Rust workspace.
- `docs/language/casts.md`: a column named like a type cannot be cast to it (`sales.(date::date)`); see the
  language changes.

## Known gaps

- **Not a language question but felt:** `x::(postgres.numeric)` needs its parentheses, and the parameters of
  a type need backticks: `` postgres.`numeric(10,2)` ``.
- **Push-down is partial on purpose.** A sort by a decimal, a date or, in SQLite, a text runs in `nq`; a filter on
  SQLite text is checked twice and cannot use an index.
- **Postgres connections have no TLS.** No package reads over HTTP.
- **A type that links to itself is never freed,** so each `open` leaks a little.
- **`recurse`** has only breadth first; a plan that holds one is not rewritten.
- **Errors in values that a reader made** (a bad date in SQLite) name the column, not the row.
- **Not tested:** JDBC and BI tools against `nq serve`; Windows and macOS.

## What I would change before building this for real

1. **Hold lists behind a shared pointer** (`Value::List(Arc<[Value]>)`). A lift copies a list for each row;
   `ms.(m => ms[m % 10])` is quadratic only for that. About 215 places.
2. **Then hold rows in columns.** In memory, a sum over 5M rows takes 1.5 s against 0.02 s in duckdb. `Batch` is
   opaque and `Storage` names the column formats, so readers need not change; the executor does.
3. **Offer an engine a subplan, not a request.** `Request` is right for one read. For joins and groups in
   Postgres or DataFusion, lower the plan to a small relational tree in the package's terms.
4. **Make a verdict per part of a request.** `Accept` is one answer for filter, order, limit and aggregate
   together; three authors asked for more, and an SQL source could then push a limit after half a filter.
5. **Let the source own its record types.** A type that links to itself is a reference cycle, and each
   `open` leaks it.
6. **Ship the differential test as part of the API**, `testing::check_requests(source)`: it generates requests,
   and compares what a reader accepts with evaluation in memory. Every package here had to write its own.
7. **Decide the language changes first.** Most of the corner cases met were in null, common types and
   constants, and packages multiply the types that meet there.

