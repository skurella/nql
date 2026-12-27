---
title: CSV and TSV
summary: Query delimited files, and write them.
order: 31
section: Sources
---

# CSV and TSV

```console
$ nq 'group(sales, by: {region}, into: {units: sum(units)})' sales.csv -t table
region  units
──────  ─────
north     286
south     273
```

`.csv` and `.tsv` files, gzipped as `.gz` or not; a glob or a directory
(`csv:dir`) of files with the same header is one list. The first line names the columns, and the types are
inferred from the whole file.

```console
$ nq schema sales.csv
it, sales: list(sales)

sales
  date       text
  region     text
  product    text
  units      int
  revenue    decimal
```

## Options

| Option | |
| --- | --- |
| `header` | `false`: the first line is data, columns are `column1`, `column2`, … |
| `delimiter` | one character; a comma, or a tab for `.tsv` |
| `types` | `infer` (default) or `text` |
| `type` | the type of each row, `struct(…)` of the columns, in place of inferring it |

```console
$ printf 'a;b\n1;x\n2;\n' > semi.csv
$ nq 'it' 'semi.csv?delimiter=;'
[{"a": 1, "b": "x"}, {"a": 2, "b": null}]
$ nq 'it[0]' sales.csv -O types=text
{
  "date": "2025-01-09",
  "region": "north",
  "product": "Green tea 100g",
  "units": "15",
  "revenue": "96.00"
}
```

## Types

| Column holds | NQL type |
| --- | --- |
| only whole numbers | `int`, or `decimal` if one passes 64 bits |
| numbers with a point | `decimal` |
| numbers with an exponent | `float` |
| only `true` and `false` | `bool` |
| numbers with leading zeros, such as `007` | `text` |
| anything else, dates and times included | `text` |
| an empty field somewhere | the same, optional (`?`) |

Dates are not inferred. Cast them where you need them:

```console
$ nq 'sales[:2].(date::date)' sales.csv
["2025-01-09", "2025-01-07"]
```

To fix the types, give the source a `type:` in [`nq.yaml`](config.md), as
`type: "struct(date: date, units: int)"` with a field for each column. Dates and timestamps are
read from ISO text, as `2026-03-01` and `2026-03-01T10:00:00Z`, as from [JSON](json.md). A field
that does not read as its type is an error where the query uses it; an empty one is null, which
a type without `?` does not take either. A source typed so can have an
[event time](event-time.md), and a row whose event time does not read is set aside.

A view of `nq run` with a state is read with the types its state began with: rows added later do not
change them.

## Writing

```console
$ nq 'customers.{name, country}' shop.db -o people.csv
wrote 6 rows to people.csv
$ nq 'count(it)' people.csv
6
```

A nested list or struct is written into its cell as JSON text. A null is an empty field.

## What is pushed down

Nothing. The file is parsed line by line and NQL does the rest.

## Not supported

- Other quote characters, comment lines, multiple header lines.
- A column whose name is not a word (`order id`, `2x`) shows in `*`. Name it in
  [backticks](steps.md#any-name-in-backticks), as `` it.`order id` ``. A column with an empty name cannot be named.
- Every row must have as many fields as the first line.
