---
title: Start here
summary: What NQL is, how to build nq, and a first query on five kinds of data.
order: 1
section: Start here
---

# Start here

NQL is a query language for data that nests. A value is a primitive, a struct or a list, and
a list can hold structs that hold lists, to any depth. A query reads like a path,
`orders.items.price`, with `[…]` to filter and `.{…}` to choose fields, and each step keeps
the shape of what it reads. Every expression has a type, so most mistakes are reported before
anything runs. `nq` is the command that runs NQL on JSON, CSV, Parquet, SQLite, Postgres and
git repositories.

## Build nq

You need a Rust toolchain and a C compiler. In the repository:

```console no-run
$ cd rust
$ cargo install --path crates/nq
```

The examples in this guide run in [`rust/examples/`](../../examples). Two inputs are made
there once, with `sqlite3` and `git`:

```console no-run
$ sqlite3 shop.db < shop.sql
$ ./make-project.sh
```

## Five queries

A file of JSON lines. `it` is the input, and a field with no fixed type is cast before it is
compared.

```console
$ nq 'it[level::text = "error"].{msg, status}' logs.jsonl
[{"msg": "GET /orders", "status": 500}, {"msg": "POST /login", "status": 401}]
```

A CSV file. `group` gathers rows by a key, and `into:` says what to make of each group.

```console
$ nq 'group(sales, by: {region}, into: {units: sum(units)})' sales.csv -t table
region  units
──────  ─────
north     286
south     273
```

A SQLite database. `orders` is a link made from a foreign key, so the query nests without a
join.

```console
$ nq 'customers[country = "DE"].{name, orders: orders.{id, status}}' shop.db
[
  {
    "name": "Bruno Keller",
    "orders": [{"id": 102, "status": "shipped"}, {"id": 106, "status": "paid"}]
  },
  {"name": "Dmitri Volkov", "orders": [{"id": 107, "status": "paid"}]}
]
```

A git repository. A directory with `.git` is data too: commits, branches, tags and files.

```console
$ nq 'commits[:3].{short, who: author.name, files: changes.path}' project
[
  {
    "short": "5172300",
    "who": "Maya Chen",
    "files": ["tests/test_shorten.py", "tinylink/shorten.py"]
  },
  {"short": "1a621f4", "who": "Tom Okafor", "files": ["tinylink/limits.py"]},
  {"short": "240f9c2", "who": "Priya Nair", "files": ["tinylink/limits.py"]}
]
```

A Parquet file. `sort` orders a list by the fields you name, and `[:3]` takes the first three.

```console
$ nq 'sort(sales, by: desc(units))[:3].{product, units}' sales.parquet
[
  {"product": "Green tea 100g", "units": 19},
  {"product": "Espresso beans 1kg", "units": 19},
  {"product": "Hand grinder", "units": 19}
]
```

## Where to go next

| You want to | Read |
| --- | --- |
| Learn the language from the start | [Values and types](values.md), then [Steps](steps.md) |
| Replace some `jq` | [Query JSON like jq, then beyond](../tutorials/json.md) |
| Look up how to say what you know from SQL or jq | [From SQL and jq](coming-from.md) |
| Replace some SQL | [From tables to a nested report](../tutorials/shop.md) |
| Ask about a repository | [A repository as a database](../tutorials/git.md) |
| Put sources together | [Join a repository, a database and a file](../tutorials/across.md) |
| See every option of the command | [The nq command](nq.md) |
