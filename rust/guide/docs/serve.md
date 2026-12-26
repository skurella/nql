---
title: Serving NQL
summary: Ask NQL queries from psql, psycopg or HTTP.
order: 23
section: The nq command
---

# Serving NQL

A server answers NQL over the Postgres protocol, so `psql`, psycopg, JDBC and
other Postgres clients can send NQL where they send SQL. It can answer HTTP too.

It is not a command of `nq` yet. It is the `nql-serve` library, with an example
program that opens JSON, CSV, SQLite and git. In `rust/examples`, after
`./make-project.sh` and `sqlite3 shop.db < shop.sql`:

```console no-run
$ cargo run -p nql-serve --example serve -- git:project shop=shop.db logs=app.ndjson --http 127.0.0.1:8080
postgres on 127.0.0.1:5433
http on 127.0.0.1:8080
```

The input without a name is `it`, and its fields are names, as in `nq`. Give at
most one: a second one replaces it.

## psql

```console no-run
$ psql -h localhost -p 5433 -c 'commits[:3].{short, summary}'
  short  |                summary
---------+----------------------------------------
 5172300 | Fix a slug collision: eight characters
 1a621f4 | Allow 120 requests a minute
 240f9c2 | Limit how often a client may ask
(3 rows)

$ psql -h localhost -p 5433 -c 'shop.customers[:3].{name, joined, orders: orders.status}'
     name     |   joined   |           orders
--------------+------------+-----------------------------
 Ada Byron    | 2024-01-15 | ["shipped","shipped","new"]
 Bruno Keller | 2024-02-03 | ["shipped","paid"]
 Chiara Rossi | 2024-03-21 | ["cancelled","new"]
(3 rows)

$ psql -h localhost -p 5433 -c 'commits[0].summry'
ERROR:  no field 'summry'
LINE 1: commits[0].summry
        ^
```

A list of structs is one row per element, with a column per field. Any other
result is a `value` column. Lists and structs in a column are `jsonb`.

`\dt` lists the lists you can query. It does not look inside a database you named,
such as `shop`.

```console no-run
$ psql -h localhost -p 5433 -c '\dt'
         List of relations
 Schema |   Name   | Type  | Owner
--------+----------+-------+-------
 public | branches | table | nql
 public | commits  | table | nql
 public | files    | table | nql
 public | logs     | table | nql
 public | tags     | table | nql
(5 rows)
```

## psycopg

```python
import psycopg

with psycopg.connect("host=localhost port=5433 dbname=nql", autocommit=True) as conn:
    for row in conn.execute("shop.customers[:3].{name, joined, n: count(orders)}"):
        print(row)
```

```console no-run
$ python query.py
('Ada Byron', datetime.date(2024, 1, 15), 3)
('Bruno Keller', datetime.date(2024, 2, 3), 2)
('Chiara Rossi', datetime.date(2024, 3, 21), 2)
```

Dates, numbers and texts arrive as their Python types.

## HTTP

`POST /query` takes the query as the body. `GET /schema` gives the names and
types.

```console no-run
$ curl -s localhost:8080/query -d 'commits[:2].{short, summary}'
[{"short":"5172300","summary":"Fix a slug collision: eight characters"},{"short":"1a621f4","summary":"Allow 120 requests a minute"}]
$ curl -s 'localhost:8080/query?format=ndjson' -d 'commits[:2].short'
"5172300"
"1a621f4"
$ curl -s localhost:8080/query -d 'nope'
{"error":{"message":"name 'nope' not in scope","code":"42000","position":1}}
```

## Passwords and limits

The server listens on loopback and trusts it. To listen elsewhere you must give a
password, `--password TEXT`, asked of every user name. There is **no TLS**: over a
network, rows and results are sent in the clear.

- One query per message. NQL has no parameters such as `$1`.
- No transactions. `BEGIN`, `SET` and `SHOW` get fixed answers; each query reads
  the sources anew.
- Of the Postgres catalog only `\dt` and `\d` are answered, so a BI tool that
  explores the schema finds little.
- HTTP errors give the message and a position, not the caret or the list of names
  that `nq` shows.

## In your program

A server takes a session, so it serves whatever you opened in it:

```rust ignore
let server = nql_serve::serve(Arc::new(session), nql_serve::ServeOptions::default())?;
server.run();
```
