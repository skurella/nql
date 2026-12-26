# Writing a package

The guide says how to write one:

- [Write a package](guide/tutorials/write-a-package.md): a whole package, step by step.
- [The package API](guide/docs/packages.md): sources, readers, links, requests, writers.
- [Types and values](guide/docs/types.md): types, the `Value` each takes, batches, options,
  files.

The design is [PACKAGES_PLAN.md](PACKAGES_PLAN.md). Only for the packages of this
repository, `rust/crates/nql-*`:

- A crate `nql-<name>` with a public `package()`, using `nql::package::prelude::*`. It
  depends on `nql` with a path and on as few other crates as it can.
- A reader gives its rows in batches of about `BATCH_ROWS`, checks `run.is_cancelled()`
  between them, and ends a cancelled read with `Err(PackageError::cancelled())`.
- Use a standard type only where the source has no type of its own.
- A source that changes gives a `Feed` from `Reader::feed`; a log of lines is
  followed with `package::Lines`. `Commits::next` waits no longer than asked and
  ends a cancelled wait. A place that keeps a value current is a `Replica`
  (`Package::keep`); `package::Rewritten` makes one of a file's writer.
  `testing::Tables` is a source that changes, to test what follows one.
- A file that is missing or cannot be parsed is a `PackageError` that names the file, and
  the line.
- Tests use `nql::package::testing::{read, follow}` on real files and databases, and
  compare with another tool where there is one. Data varies: an empty list, a null, a
  long text, the ends of a domain.
- Comments say what and why in a line; no comment repeats the code.
