---
title: "Write a package: the file system as a database"
summary: Make a directory something NQL can query, in one Rust file.
order: 6
rust-crate: nql-fs
---

# Write a package: the file system as a database

A package teaches NQL to read something. We write `fs`, whose source is a
directory:

```console
$ nq 'recurse(it, f => f.entries[name != ".git"])[kind = "file"].{path, lines: count(lines)}' fs:project -t table
path                   lines
─────────────────────  ─────
README.md                  5
tests/test_metrics.py      8
tests/test_shorten.py      5
tinylink/limits.py        11
tinylink/metrics.py       11
tinylink/server.py        16
tinylink/shorten.py        5
tinylink/store.py         18
```

Each file is a record with `name`, `path`, `size`, `modified`, `kind` and
`extension`. Its `entries`, `parent`, `text` and `lines` are **links**: fields
that are read only where a query names them.

You will write four things: the package, the type of a file, a function that
makes a row, and a reader for the links. The finished crate is
[`rust/crates/nql-fs`](../../crates/nql-fs/src/lib.rs). The pieces below are
copied from it, and a test checks that they still are.

## Start

```text
[dependencies]
nql = { path = "../nql", default-features = false, features = ["std"] }
serde = { version = "1.0.230", features = ["derive"] }
```

```rust ignore
use nql::package::prelude::*;
use nql::package::{function, path_of};
use nql::types::time::Timestamp;
use serde::Deserialize;
```

## The package

A `Package` says what it is (`manifest`) and opens sources (`open`). There is
one per program. It takes its options as a struct of your own, so a misspelled
option is an error that names the ones there are.

```rust ignore
pub fn package() -> Fs {
    Fs
}

pub struct Fs;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FsOptions {
    location: Option<String>,
    path: Option<String>,
}
```

`location` is what a user writes on the command line: `fs:project`.

```rust ignore
    fn manifest(&self) -> Manifest {
        Manifest::new("fs", "A directory: its files, their text and lines")
            .schemes(&["fs"])
            .option("location", "the directory, or fs:DIR")
            .option("path", "the same as location")
    }
```

`open` checks the directory and gives a **source**: a type and a reader. Our
source is one value, the record of the root directory, which we know right away.
`Source::value` is a source that is already in memory.

```rust ignore
        let row = row(&root, ".", &Request::default())?;
        Ok(Source::value(file_type(&Arc::new(root)), row))
```

Because the input is one struct, a query can say its fields and links without
`it`: `entries`, `name`.

## The type of a file

A **record** is a struct type with a name. It has stored fields, then links.

```rust ignore
    let file = record(
        "file",
        vec![
            field("name", string.clone()),
            field("path", string.clone()),
            field("size", int.clone()),
            field("modified", time),
            field("kind", primitive(&kind_type())),
            field("extension", optional(string.clone())),
        ],
    );
```

The names `string`, `int` and `time` are standard types:

```rust ignore
    let std = |name| primitive(&PrimitiveType::new(name));
    let (string, int, time) = (std("text"), std("int"), std("timestamp"));
```

A line of a file is a struct with no name:

```rust ignore
    let line = vec![field("number", int), field("text", string.clone())];
    let line = NqlType::structure(line, false);
```

A link names its type, the stored fields that are its **key**, and a reader.
Ours is one struct for all four links, which says which one it is:

```rust ignore
enum What {
    Entries,
    Parent,
    Text,
    Lines,
}

struct FsLink {
    root: Arc<PathBuf>,
    what: What,
}
```

```rust ignore
    let reader = |what| FsLink {
        root: root.clone(),
        what,
    };
```

Ours are all keyed by `path`. Because the record exists before its links, a link
can lead back to it: `entries` is a list of files, and so `recurse` works.

```rust ignore
    file.link("entries", list(file.ty()), &["path"], reader(What::Entries));
    file.link(
        "parent",
        optional(file.ty()),
        &["path"],
        reader(What::Parent),
    );
    file.link("text", optional(string), &["path"], reader(What::Text));
    file.link("lines", list(line), &["path"], reader(What::Lines));
```

The type says how many rows a key gives. `list(T)` is any number, `T?` is none or
one, `T` is exactly one.

`kind` has a type of our own: one of four texts. NQL then catches a typo before
it reads anything. A query, or `nq.yaml`, can name the type as `fs.kind` only if
the package lists it:

```rust ignore
    fn types(&self) -> Vec<PrimitiveType> {
        vec![kind_type()]
    }
```


```rust ignore
fn kind_type() -> PrimitiveType {
    let kinds = ["file", "dir", "symlink", "other"].map(Arc::from);
    let domain = Domain::OneOf(Arc::from(kinds));
    PrimitiveType::of_package("fs", "kind", domain, Storage::Utf8)
}
```

```console
$ nq 'entries[kind = "folder"]' fs:project
error: "folder" is not a value of fs.kind

1 | entries[kind = "folder"]
  |                ^^^^^^^^
```

## A row

A row is a `Value::Struct` of the **stored** fields, in the type's order. Links
are not in it.

`request.uses(field)` says whether the query needs a field. Those it does not
need may be null, so we ask the file system about a file only when we have to.

```rust ignore
    // A stat per file, only where the query needs one.
    let (mut size, mut modified, mut kind) = (Value::Null, Value::Null, Value::Null);
    if ["size", "modified", "kind"].iter().any(|f| request.uses(f)) {
```

```rust ignore
    Ok(Value::Struct(vec![
        Value::Text(name.into()),
        Value::Text(path.into()),
        size,
        modified,
        kind,
        extension,
    ]))
```

## Reading the links

A `Reader` has one job: given some **keys**, give the rows of each. It is given
the keys of all the files a query asks about at once, each once. A database
reader would turn them into one query. We loop.

```rust ignore
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let mut found = Vec::new();
        for (index, key) in keys.iter().enumerate() {
            if run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            let [Value::Text(path)] = key.as_slice() else {
                return Err(PackageError::new(format!("not a path: {key:?}")));
            };
            let rows = self.rows(path, request)?;
            found.extend(rows.into_iter().map(|row| (index, row)));
        }
        Ok(Batches::keyed(found))
    }
```

Each row carries the index of its key. NQL builds the lists, fills in null for a
missing `parent`, and puts them where they belong. A key never holds a null.

`rows` is plain `std::fs`. A directory's entries are sorted by name, so that a
query gives the same result each time:

```rust ignore
                names.sort();
                let paths = request.limited(names).map(|name| match path {
                    "." => name,
                    _ => format!("{path}/{name}"),
                });
                paths.map(|p| row(&self.root, &p, request)).collect()
```

A symbolic link is a file of kind `symlink` with no entries, so `recurse` cannot
go round in circles.

A read that cannot be done, such as a directory without permission, returns a
`PackageError` that names the file. It ends the query.

## Doing some of the work

NQL can do everything with the rows: filter, sort, count. A reader may offer to
do part of it, to read less. NQL asks with `accept`. The answer is `Exactly`
(same result as NQL would give), `AtLeast` (these rows or more, so NQL filters
again) or `No`.

We take a limit, and the fields used (which every `Exactly` answer covers). A
filter or an order we leave to NQL. `asks_only` says that the request holds
nothing else.

```rust ignore
    fn accept(&self, request: &Request) -> Accept {
        match request.asks_only(&[Part::Limit, Part::Fields]) {
            true => Accept::Exactly,
            false => Accept::No,
        }
    }
```

The limit is **per key**: `entries[:2]` of ten directories is up to twenty rows.
`request.limited` takes of one key's rows what the limit says, as we saw above
for the names.

`describe` is what `nq explain` shows of a read. It is how you see that the limit
and the fields arrived:

```console
$ nq explain 'entries[:2].name' fs:project
read  entries of file: /examples/project, at most 2 each, names only
```

## A function

A query matches names with the standard text functions. A pattern such as
`*.rs` is easier, so the package adds `glob`. `functions` declares it: its name,
parameters, result and kernel.

```rust ignore
        let parameters = [("path", text()), ("pattern", text())];
        let glob = function("glob", &parameters, PrimitiveType::bool())
            .doc(
                "Whether a path matches a pattern of `*`, `**` and `?`.",
                r#"glob("src/lib.rs", "*.rs")"#,
            )
            .kernel(|args| match args {
                [Value::Text(path), Value::Text(pattern)] => {
                    Ok(Value::Bool(matches(path, pattern)))
                }
                _ => Err("glob takes two texts".to_string()),
            });
        vec![glob]
```

The kernel gets one value per parameter, never a null: a null argument gives null
without a call. An `Err` is an error value in the result. A query then says
`entries[glob(path, "*.md")].name`.

## Test it

`nql::package::testing` reads a source and follows its links, and checks every
row against the type. Test with a real directory, of uneven sizes: an empty one,
a file that is not text, two files of one name.

```rust ignore
    let source = open(&root);
    let rows = read(&source).unwrap();
    let entries = follow(&source.ty, &rows, "entries").unwrap();
    assert_eq!(names(&entries[0]), ["README.md", "docs", "empty", "src"]);
```

## Use it

A `Session` holds packages and sources. Add yours, open a location, run a query.

```rust
use nql::package::Options;
use nql::session::Session;

fn main() -> Result<(), nql::session::Error> {
    let mut session = Session::new().with(nql_fs::package());
    session.open_location(None, "fs:src", Options::new())?;
    let query = r#"recurse(entries, f => f.entries)[name = "lib.rs"].path"#;
    let paths = session.prepare(query)?.run()?;
    println!("{paths:?}"); // List([Text("lib.rs")])
    Ok(())
}
```

The result is an NQL `Value`. To get Rust structs out, see
[Query your own structs](embed.md).

## Add it to `nq`

`nq` is a session with the packages of the repository
([`workspace.rs`](../../crates/nq/src/workspace.rs)). One line adds ours, and
`fs:DIR`, `nq packages fs` and `nq.yaml` work at once.

```rust ignore
        .with(nql_fs::package())
```

```console
$ nq packages fs
fs: A directory: its files, their text and lines

  read
  opens: fs:…

options (after the location as ?name=value, or with -O, or in nq.yaml):
  location  the directory, or fs:DIR
  path      the same as location

types, as in x::(fs.kind):
  fs.kind
$ nq 'entries.{name, kind, size}' fs:project -t table
name       kind  size
─────────  ────  ────
.git       dir      0
README.md  file   115
tests      dir      0
tinylink   dir      0
$ nq 'recurse(it, f => f.entries)[extension = "py"].path' fs:project
[
  "tests/test_metrics.py",
  "tests/test_shorten.py",
  "tinylink/limits.py",
  "tinylink/metrics.py",
  "tinylink/server.py",
  "tinylink/shorten.py",
  "tinylink/store.py"
]
```

`extension` is `text?`. A file without one is not kept.

## What this package does not do

- It reads only. A package that writes gives a `Writer` from `create`.
- It has no filter pushdown: a filter runs after the entries are read.
- File names that are not UTF-8 are shown with replacement characters, and then
  cannot be opened.
- A type that links to itself is never freed: each `open` keeps a little memory
  until the program ends.
