---
title: The package API
summary: How a file format, a database or your own program gives data to NQL.
order: 40
section: Packages
rust-crate: nql-fs
---

# The package API

A package teaches NQL to read or write something. Here is the smallest source, a
list of numbers:

```rust
use nql::package::prelude::*;
use nql::session::Session;

struct Numbers;

impl Reader for Numbers {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_rows((1..=5).map(Value::Int).collect()))
    }

    fn describe(&self, _request: &Request) -> String {
        "the numbers 1 to 5".to_string()
    }
}

fn main() -> std::result::Result<(), nql::session::Error> {
    let mut session = Session::new();
    let ty = list(primitive(&PrimitiveType::new("int")));
    session.bind("numbers", Source::new(ty, Numbers));
    let sum = session.prepare("sum(numbers[it % 2 = 1])")?.run()?;
    assert_eq!(sum, Value::Int(9));
    Ok(())
}
```

A **source** is a type and a **reader**. NQL checks the query against the type,
then asks the reader for rows. The rest of the language is NQL's job.

[Write a package](../tutorials/write-a-package.md) builds a complete one.

## Package, source and writer

A `Package` is the kind of thing: `sqlite`. There is one per program. It names
its types and options, opens a `Source` for one database file and creates a
`Writer` for one output file.

```rust ignore
pub trait Package: Send + Sync {
    fn manifest(&self) -> Manifest;
    fn types(&self) -> Vec<PrimitiveType>;
    fn functions(&self) -> Vec<ScalarFunction>;
    fn type_named(&self, text: &str) -> Option<PrimitiveType>;
    fn recognizes(&self, _location: &str) -> bool;
    fn open(&self, _options: Options, _context: &Context) -> Result<Source>;
    fn create(&self, _options: Options) -> Result<Box<dyn Writer>>;
}

pub struct Source {
    pub ty: NqlType,
    pub reader: Arc<dyn Reader>,
}
```

All but `manifest` have a default. `open` reads only what the type needs: a
schema, a header. `Options` are what a user gave, and `parse` reads them into your
own struct.

A session holds them:

| Method | Does |
| --- | --- |
| `Session::new().with(package)` | adds a package |
| `open(name, package, options)` | opens a source by package name |
| `open_location(name, location, options)` | picks the package by scheme, extension or `recognizes` |
| `bind(name, source)` | names a source you made |
| `relate(from, name, to, on)` | declares a link between sources |
| `define(name, query)` | names a query |
| `prepare(query)` | types and plans: `ty()`, `explain()`, `run()`, `write_to()` |

`nq` is such a session, with the packages of the repository.

## Functions

A package can add functions, such as `glob(path, "*.rs")` of
[nql-fs](../tutorials/write-a-package.md#a-function). `package::function` takes a
name, the parameters and the result's type, and a kernel that gets one value per
parameter:

```rust
use nql::package::function;
use nql::package::prelude::*;

let text = PrimitiveType::new("text");
let shout = function("shout", &[("of", text.clone())], text)
    .doc("The text in capitals.", r#"shout("hi")"#)
    .kernel(|args| match args {
        [Value::Text(of)] => Ok(Value::Text(of.to_uppercase().into())),
        _ => Err("not a text".to_string()),
    });
```

A null argument gives null without a call, and an `Err` is an error value. A
`text` parameter also takes a package's text types. A name that a function
already has is refused when the package is added.

## One Reader

```rust ignore
pub trait Reader: Send + Sync {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches>;
    fn accept(&self, _request: &Request) -> Accept;
    fn describe(&self, request: &Request) -> String;
}

pub type Key = Vec<Value>;
```

`read` gives the rows **of each key**. A source is read with one empty key. A
link is read with the values of some fields of its row. There is nothing else to
implement, for a file, a database or a function of your program.

Rows come in **batches**, an iterator, so a reader of a large file holds one at a
time. A row carries the index of its key. A `Run` says whether the query was
cancelled, and identifies it, so that a database reader can give all its reads
one snapshot.

## Keys and links

A **record** is a struct type with a name, which can have links. A **link** is a
field of a record that is read only where a query names it. It has a type, the
fields that make its key, and a reader.

```rust
use nql::package::prelude::*;
use nql::session::Session;

/// For each number given as a key, its divisors.
struct Divisors;

impl Reader for Divisors {
    fn read(&self, keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        let mut rows = Vec::new();
        for (index, key) in keys.iter().enumerate() {
            let [Value::Int(n)] = key.as_slice() else {
                return Err(PackageError::new("not a number"));
            };
            let divisors = (1..=*n).filter(|d| n % d == 0);
            rows.extend(divisors.map(|d| (index, Value::Int(d))));
        }
        Ok(Batches::keyed(rows))
    }

    fn describe(&self, _request: &Request) -> String {
        "divisors".to_string()
    }
}

fn main() -> std::result::Result<(), nql::session::Error> {
    let int = primitive(&PrimitiveType::new("int"));
    let number = record("number", vec![field("n", int.clone())]);
    number.link("divisors", list(int), &["n"], Divisors);

    let rows = [6, 6, 7].map(|n| Value::Struct(vec![Value::Int(n)]));
    let mut session = Session::new();
    let ty = list(number.ty());
    session.bind("numbers", Source::value(ty, Value::List(rows.to_vec())));
    let counts = session.prepare("numbers.(count(divisors))")?.run()?;
    assert_eq!(counts, Value::List([4, 4, 2].map(Value::Int).to_vec()));
    Ok(())
}
```

`divisors` was asked for keys 6 and 7, once each, in one call. A row's struct
holds its stored fields only, not its links.

The type of a link says how many rows each key gives: `list(T)` any number, `T?`
none or one, `T` one. A link may lead back to its own record, so
`parents` of a commit is a link. `*` and the output of a query leave links out.

A link need not be code of yours. `session.relate` (or `links` in
[`nq.yaml`](config.md#links)) pairs the fields of two sources, of any packages.
The session reads the target and matches the rows, or, where the target's reader
accepts `by`, asks it for just those keys.

## Bulk reads

The executor works on all rows at once, so a link is one read per query step, not
one per row. A database answers it with one query:

```console
$ nq explain 'customers.{name, n: count(orders)}' shop.db
read  customers: SELECT t."id" AS c0, t."name" AS c1 FROM "customers" AS t ORDER BY t."id", t._rowid_
read  orders of customers: WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT nq_key, count(*) FROM (SELECT k.ord AS nq_key FROM k JOIN "orders" AS t ON t."customer_id" = k.k0) AS q GROUP BY nq_key
```

Two SQL statements for six customers, not seven.

## Requests and accept

A query that filters, sorts or counts could be answered with fewer rows. Before
running, NQL offers each read a `Request`, and the reader says how much of it it
does itself. NQL asks several times: with the filter first, then with the order,
limit or aggregate added, and last with the fields.

```rust ignore
pub struct Request {
    pub by: Vec<String>,
    pub filter: Vec<RowExpr>,
    pub order: Vec<(RowExpr, Direction)>,
    pub limit: Option<Limit>,
    pub aggregate: Option<Vec<Aggregation>>,
    pub fields: Option<Vec<String>>,
}

pub enum Accept {
    No,
    AtLeast,
    Exactly,
}
```

| Answer | Meaning |
| --- | --- |
| `No` | NQL does it |
| `AtLeast` | you get at least those rows; NQL filters them again |
| `Exactly` | the same result as NQL would give; it leaves the plan |

The request is for each key by itself: a limit of 2 is two rows per key.
`fields` are those the query uses; the others may be null. `by` is set for a
link made by `relate`: the fields of the target's rows that the keys hold. For
your own link's reader, and for a source read whole, it is empty.

`Exactly` means just what NQL would give on the whole rows: a filter drops a row
whose condition is null, order is NQL's (nulls last ascending, text by code
point), and an error value stays an error. The verdict is for the whole request.
`AtLeast` is only for a filter: with an order, a limit or an aggregate in the
request, answer `No` instead. If you cannot promise, answer `No`, and the query
still works. `RowExpr` is a field, a literal or a call, with NQL's function
names.

A field may hold an error value where the data is not of its type. A reader that
filters keeps the rows whose filtered fields hold errors and answers `AtLeast`, so
that NQL sees the error. A reader accepts an order only by fields that hold none.
`request.asks_only(&[Part::Limit, Part::Fields])` says that nothing else is asked,
and `request.limited(rows)` applies the limit to one key's rows.

Only rows that are structs are offered anything. `run.state(key, init)` keeps
something for one run of a query, such as the transaction all reads of a
database see.

```rust
use nql::package::prelude::*;
use nql::session::Session;

struct Naturals;

impl Reader for Naturals {
    fn read(&self, _keys: &[Key], request: &Request, _run: &Run) -> Result<Batches> {
        let row = |n| Value::Struct(vec![Value::Int(n)]);
        // The first 1000, and of those the ones the limit says.
        Ok(Batches::of_rows(request.limited(0..1000).map(row).collect()))
    }

    fn accept(&self, request: &Request) -> Accept {
        match request.asks_only(&[Part::Limit, Part::Fields]) {
            true => Accept::Exactly,
            false => Accept::No,
        }
    }

    fn describe(&self, request: &Request) -> String {
        format!("naturals, {:?}", request.limit)
    }
}

fn main() -> std::result::Result<(), nql::session::Error> {
    let mut session = Session::new();
    let n = field("n", primitive(&PrimitiveType::new("int")));
    let ty = list(record("natural", vec![n]).ty());
    session.bind("naturals", Source::new(ty, Naturals));
    let query = session.prepare("naturals[2:5].n")?;
    assert!(query.explain().contains("take: Some(3)"));
    assert_eq!(query.run()?, Value::List([2, 3, 4].map(Value::Int).to_vec()));
    Ok(())
}
```

## A source that changes

`nq --follow` and `nq run` need one more thing of a source: a **log** of what happens to its
rows. A reader gives it as a `Feed`. Opened, a log gives commits: first the rows there are,
then what happens to them, each with the position to go on from.

```rust
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::package::prelude::*;
use nql::session::Session;

/// Numbers that a program adds to.
#[derive(Clone, Default)]
struct Numbers(Arc<Mutex<Vec<i64>>>);

impl Reader for Numbers {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        let all = self.0.lock().unwrap();
        Ok(Batches::of_rows(all.iter().map(|&n| Value::Int(n)).collect()))
    }

    fn describe(&self, _request: &Request) -> String {
        "numbers in memory".to_string()
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(self.clone()),
            table: "numbers".to_string(),
            // The log names each row with an id, here its place.
            names: Names::Given,
            // Rows only come, each after those there are.
            grows: true,
            appends: true,
        })
    }
}

impl Log for Numbers {
    fn open(&self, _: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        // A position is what a commit gave: here how many numbers were read.
        let next = match from {
            None => 0,
            Some(Value::Int(n)) => *n as usize,
            Some(_) => return Err(PackageError::new("not a position of numbers")),
        };
        let (numbers, run) = (self.clone(), run.clone());
        Ok(Box::new(Tail { numbers, next, run }))
    }

    fn describe(&self) -> String {
        "numbers in memory".to_string()
    }
}

struct Tail {
    numbers: Numbers,
    next: usize,
    run: Run,
}

impl Commits for Tail {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        if self.run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        let all = self.numbers.0.lock().unwrap().clone();
        let new = all.iter().enumerate().skip(self.next);
        let rows: Vec<(Id, Value)> = new.map(|(i, &n)| (Id::index(i), Value::Int(n))).collect();
        if rows.is_empty() {
            std::thread::sleep(wait);
        }
        self.next = all.len();
        let changes = match rows.is_empty() {
            true => Vec::new(),
            // The one table the log was opened for, and its partition.
            false => vec![(0, TableChange::Append { part: 0, rows })],
        };
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.next as i64)),
            caught_up: true,
            ..Commit::default()
        })
    }
}

fn main() -> std::result::Result<(), nql::session::Error> {
    let numbers = Numbers::default();
    numbers.0.lock().unwrap().extend([1, 2]);
    let mut session = Session::new();
    let ty = list(primitive(&PrimitiveType::new("int")));
    session.bind("numbers", Source::new(ty, numbers.clone()));

    let query = session.prepare("sum(numbers)")?;
    let mut following = query.follow(Run::new())?;
    let mut until = |wanted: i64| -> std::result::Result<(), nql::session::Error> {
        loop {
            following.next(Duration::from_millis(10))?;
            if following.value().map(|v| v.to_value()) == Some(Value::Int(wanted)) {
                return Ok(());
            }
        }
    };
    until(3)?;
    numbers.0.lock().unwrap().push(4);
    until(7)
}
```

Rows that change need more: `Names::Fields` for a primary key, and `TableChange::Rows` with
inserts, updates and deletes. `Commits::stored` says up to where the log may forget, and a
quiet `next` waits no longer than asked. A source whose rows carry an event time gives its
partitions, with `Batch::of_partition` and an `Append` of no rows for each, so that
[`lateness`](event-time.md) can be judged. With the `testing` feature, `nql::package::testing::Tables` is a
source that changes, to try your own queries against.

## Writers

A writer takes a query's result. It is told the type first, so it can refuse, as
Parquet refuses a result that is no list, before anything runs. Then batches of rows, then
`finish`, or `abort` when the query failed.

```rust ignore
pub trait Writer {
    fn begin(&mut self, ty: &NqlType) -> Result<()>;
    fn write(&mut self, rows: Vec<Value>) -> Result<()>;
    fn finish(&mut self) -> Result<Written>;
    fn abort(&mut self);
}
```

```rust
use nql::package::prelude::*;
use nql::session::Session;

#[derive(Default)]
struct Count(u64);

impl Writer for Count {
    fn begin(&mut self, _ty: &NqlType) -> Result<()> {
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        self.0 += rows.len() as u64;
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        Ok(Written { rows: self.0, to: None })
    }
}

fn main() -> std::result::Result<(), nql::session::Error> {
    let query = Session::new().prepare("[1, 2, 3][it > 1]")?;
    assert_eq!(query.write_to(&mut Count::default())?.rows, 2);
    Ok(())
}
```

A file writer writes through `AtomicFile`, so that a failed query leaves no half
file.

## Errors

| | Ends the query? | For |
| --- | --- | --- |
| `Err(PackageError)` | yes | a missing file, a broken line, a refused connection |
| `Value::Error("…")` in a row | only if the result needs it | one value its type cannot hold |

## Test your package

`nql::package::testing` has `read` and `follow`. They call your reader the way
NQL does and check every value against its type.

The values, types and helpers you need to write one are listed in
[Types and values](types.md).
