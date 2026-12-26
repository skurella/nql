---
title: Output
summary: Formats, writing files and writing database tables.
order: 22
section: The nq command
---

# Output

The result is JSON, and what fits in the width is on one line. It is the same in
a terminal and a pipe.

## Formats

`-t` chooses `json`, `ndjson`, `csv`, `table` or `raw`.

```console
$ nq 'group(sales, by: {region}, into: {units: sum(units)})' sales.csv -t ndjson
{"region":"north","units":286}
{"region":"south","units":273}
$ nq 'group(sales, by: {region}, into: {units: sum(units)})' sales.csv -t table
region  units
──────  ─────
north     286
south     273
$ nq 'customers[:3].{name, email}' shop.db -t csv
name,email
Ada Byron,ada@example.com
Bruno Keller,bruno@example.com
Chiara Rossi,chiara@example.com
$ nq 'tags.name' project -t raw
v0.1.0
v0.2.0
v1.0.0
v1.0.1
```

`raw` prints texts without quotes, one per line: for shell loops. A list or
struct that is one of the values is printed as JSON, or in `table` as a compact
form, on one line however long it is.

CSV holds flat rows only. A query with a nested list is refused before it runs:

```console
$ nq 'customers.{name, orders: orders.status}' shop.db -t csv
error: CSV cannot hold field 'orders', a list(sqlite.text)
CSV has one value per cell: pick scalar fields, or use -t ndjson
```

A null is an empty field in CSV, and `-` in a table.

## Files

`-o` writes a file, in the format its extension says.

```console
$ nq 'orders[status = "shipped"]' shop.db -o shipped.parquet
wrote 5 rows to shipped.parquet
$ nq 'count(it)' shipped.parquet
5
$ nq 'customers.{name, orders: orders.status}' shop.db -o nested.json
wrote 6 rows to nested.json
```

The extensions are `.json`, `.ndjson`, `.jsonl` (also with `.gz`), `.csv`,
`.tsv`, `.parquet`, `.arrow`, `.feather`, `.sqlite`, `.sqlite3` and `.db`. For
any other name, `-t` says the format, `json`, `ndjson` or `csv`:

```console
$ nq 'tags.name' project -t ndjson -o tags.txt
wrote 4 rows to tags.txt
```

A file appears whole or not at all: it is written beside its target and renamed.
A query that fails leaves the old file as it was. An existing file is replaced
without asking. Parquet and Arrow take a list of rows, not a single struct.

Options go after the name: `-o 'out.parquet?compression=none'`, or with `-O`.

## Databases

For SQLite and Postgres, `table` names the table.

```console
$ nq 'customers.{name, country}' shop.db -o 'copy.db?table=people'
wrote 6 rows to copy.db
$ nq 'count(people)' copy.db
6
```

`mode` says what to do with a table that is there:

| `mode` | |
| --- | --- |
| `create` (default) | make the table; fail if it exists |
| `append` | add rows |
| `replace` | drop the table and make it again |

```console
$ nq 'customers.{name, country}' shop.db -o 'copy.db?table=people'
error: writing table 'people' of copy.db: table "people" already exists in  CREATE TABLE "people" ("name" TEXT NOT NULL, "country" TEXT NOT NULL) at offset 14
$ nq 'customers.{name, country}' shop.db -o 'copy.db?table=people&mode=append'
wrote 6 rows to copy.db
$ nq 'count(people)' copy.db
12
```

Nested values become JSON columns (`jsonb` in Postgres). Each package's types
map to the closest column type; see [SQLite](sqlite.md) and
[Postgres](postgres.md).

A [sink](config.md#sinks) in `nq.yaml` names a target, so `-o report` is enough.

## Following

`--follow` keeps reading lines appended to a JSON lines file, and prints rows as
they match.

```console no-run
$ nq 'it[level::text = "error"].{ts, msg}' app.ndjson --follow
```

Only a query that can give a row at a time works: filters and projections, not
`group`, `sort` or a total. Ctrl-C ends it.
