---
title: Parquet and Arrow
summary: Read and write columnar files, with the columns and row groups a query needs.
order: 32
section: Sources
---

# Parquet and Arrow

```console
$ nq 'sum(it[units > 15].units)' sales.parquet
228
```

`.parquet` files, and `.arrow` or `.feather` files (the Arrow IPC format). The
types come from the file.

```console
$ nq schema sales.parquet
it, sales: list(sales)

sales
  date       utf8
  region     utf8
  product    utf8
  units      int64
  revenue    float64
```

A directory or a glob of Parquet files with one schema is one list:

```console
$ mkdir parts && cp sales.parquet parts/a.parquet && cp sales.parquet parts/b.parquet
$ nq 'count(it)' parquet:parts
114
$ nq 'count(it)' 'parts/*.parquet'
114
```

## Options

| Option | |
| --- | --- |
| `path` | a file; to read, also a directory or a glob |
| `compression` | writing: `zstd` (default), `snappy`, `lz4`, `gzip`, `none` |
| `row_group_rows` | writing: the most rows in a row group |

```console
$ nq 'sales' sales.parquet -o 'small.parquet?compression=snappy'
wrote 57 rows to small.parquet
```

## Types

| Arrow (Parquet) | NQL |
| --- | --- |
| `bool` | `bool` |
| `int8` … `uint64` | `arrow.int8` … `arrow.uint64` |
| `float16`, `float32`, `float64` | `arrow.float32`, `arrow.float64` |
| `decimal(p,s)` | `arrow.decimal(p,s)` |
| `utf8` | `arrow.utf8` |
| `binary`, fixed size binary | `arrow.binary`, `arrow.fixed_binary(n)` |
| `date` | `arrow.date` |
| timestamps | `arrow.timestamp(unit)`, `arrow.timestamp(unit,UTC)` |
| time, duration, interval | text; comparable only for equality |
| struct, list | struct, list |
| map | a list of `{key, value}` |
| dictionary | the type of its values |
| the `arrow.json` extension | `dynamic` |

A nullable column is optional. A column of any other Arrow type is read as error
values, so that the other columns still work.

Writing goes by storage, so any package's types keep their shape: a
`postgres.numeric(10,2)` becomes a `decimal128(10,2)`.

```console
$ nq 'commits[:2].{short, author, parents: parents.short}' project -o commits.parquet
wrote 2 rows to commits.parquet
$ nq schema commits.parquet
it, commits: list(commits)

commits
  short      utf8
  author     {name: utf8, email: utf8, time: timestamp(us,UTC)}
  parents    list(utf8)
```

## What is pushed down

The columns the query uses, a limit, and, for Parquet, skipping row groups whose
statistics rule out a filter. `nq explain` shows it:

```console
$ nq explain 'it[units > 25].product' sales.parquet
read    it: parquet sales.parquet [2 of 5 columns; units > 25]
filter  units > 25
```

`2 of 5 columns; units > 25` means two columns are read and row groups without a
large enough `units` are skipped. NQL filters the rows again.

## Not supported

- A sort, `group` or aggregate is not pushed: NQL does it on the columns it reads.
- Only a list can be written: `-o one.parquet` of a single struct is an error.
- A directory is not split into columns by its path (no Hive partitions).
