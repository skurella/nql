# Writing a package

How the packages in `rust/crates/nql-*` are written. The design is
[PACKAGES_PLAN.md](PACKAGES_PLAN.md); the API is `nql::package`
(`crates/nql/src/package/`), read it first.

- A crate `nql-<name>` with a public `package()` that gives an `impl Package`, and
  `use nql::package::prelude::*`. It depends on `nql` with a path and on as few
  other crates as it can.
- `open` reads what the type needs and no more; a type written in an option is read
  with `context.parse_type`. A `Reader` is `Send + Sync`, gives its rows in batches
  of about `BATCH_ROWS`, checks `run.is_cancelled()` between them, and ends a
  cancelled read with `Err(PackageError::cancelled())`.
- A relational reader matches keys to its rows by `value::ValueKey::matching`; a
  writer of a file writes it through `AtomicFile`.
- A struct's `Value::Struct` holds the stored fields in the type's order, and
  nothing for its links.
- A value's type comes from the source: a package's own primitive types,
  `PrimitiveType::of_package("postgres", "int4", domain, storage)`, `widening_to`
  a wider one where the source has it. Use a standard type (`PrimitiveType::new`:
  `int`, `float`, `text`, `bool`, `bytes`, `decimal`, `date`, `timestamp`,
  `dynamic`) only where the source has no type of its own (git, JSON).
- A value that its type cannot hold is `Value::Error("…")` in its place, not a
  failed read: only a query that needs it fails. A file that is missing or cannot
  be parsed at all is a `PackageError` that names the file, and the line.
- `accept` says `Exactly` only for what gives the same result as NQL in memory:
  nulls, errors, order, text comparison.
- A source that changes gives a `Feed` from `Reader::feed`; a log of lines is
  followed with `package::Lines`. `Commits::next` waits no longer than asked and
  ends a cancelled wait. A place that keeps a value current is a `Replica`
  (`Package::keep`); `package::Rewritten` makes one of a file's writer.
  `testing::Tables` is a source that changes, to test what follows one.
- Tests use `nql::package::testing::{read, follow}`, which check every row against
  its type, on real files and databases, and compare with another tool where there
  is one. Data varies: an empty list, a null, a long text, the ends of a domain.
- Comments say what and why in a line; no comment repeats the code.
