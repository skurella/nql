---
title: Serving NQL
summary: Ask NQL queries from psql, psycopg or HTTP.
order: 23
section: The nq command
---

# Serving NQL

A server answers NQL over the Postgres protocol, so `psql`, psycopg, JDBC and
other Postgres clients can send NQL where they send SQL. It can answer HTTP too.

`nq serve` takes the same inputs and `nq.yaml` as `nq` itself. In
`rust/examples`, after `./make-project.sh` and `sqlite3 shop.db < shop.sql`:

```console no-run
$ nq serve git:project shop=shop.db logs=app.ndjson --http 8080
connect with: psql -h 127.0.0.1 -p 5433
or over HTTP:  curl --data 'QUERY' http://127.0.0.1:8080/query
names: deploys, it, logs, project, releases, repo, sales, shop  (end a query with ;  Ctrl-C stops)
```

The names are the inputs and everything `nq.yaml` configures. The input without a
name is `it`, and its fields are names too. A server reads its sources anew for
each query, so standard input cannot be served.

`--listen ADDR` (default `127.0.0.1:5433`) and `--http ADDR` take a port or
`host:port`.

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
HINT:  names here: sha, short, summary, message, author, committer, parent_count, parents, files, changes
```

A list of structs is one row per element, with a column per field. Any other
result is a `value` column. Lists and structs in a column are `jsonb`.

`\dt` lists the lists you can query, those of a repository or database under its
name, and `releases` is a named query:

```console no-run
$ psql -h localhost -p 5433 -c '\dt'
          List of relations
 Schema |   Name   | Type  | Owner
--------+----------+-------+-------
 public | branches | table | nql
 public | commits  | table | nql
 public | deploys  | table | nql
 public | files    | table | nql
 public | logs     | table | nql
 public | releases | table | nql
 public | sales    | table | nql
 public | tags     | table | nql
 ...
 shop   | customers   | table | nql
 ...
(17 rows)

$ psql -h localhost -p 5433 -c 'releases'
  name  |                summary                 | live
--------+----------------------------------------+------
 v0.1.0 | Test the slugs                         |    0
 v0.2.0 | Add links with a function              |    1
 v1.0.0 | Allow 120 requests a minute            |    1
 v1.0.1 | Fix a slug collision: eight characters |    0
(4 rows)
```

`\d` describes one of them:

```console no-run
$ psql -h localhost -p 5433 -c '\d shop.customers'
              Table "shop.customers"
 Column  |  Type  | Collation | Nullable | Default
---------+--------+-----------+----------+---------
 id      | bigint |           | not null |
 name    | text   |           | not null |
 country | text   |           | not null |
 email   | text   |           |          |
 phone   | text   |           |          |
 joined  | date   |           | not null |
```

## psycopg

```text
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

The server listens on loopback and trusts it. `NQ_PASSWORD` sets a password,
asked of every client under any user name, and listening on another address
needs one:

```console no-run
$ nq serve shop.db --listen 0.0.0.0:5433
error: listening on 0.0.0.0:5433, which is not a loopback address, takes a password: set NQ_PASSWORD
$ NQ_PASSWORD=secret nq serve shop.db --listen 0.0.0.0:5433
```

There is **no TLS**: over a network, queries and results are sent in the clear.

- One query per message. NQL has no parameters such as `$1`.
- No transactions. `BEGIN`, `SET` and `SHOW` get fixed answers.
- Of the Postgres catalog, `\dt`, `\d`, `\d name` and simple queries of
  `information_schema.tables` and `.columns` are answered; a BI tool that asks
  `pg_catalog` itself finds nothing.
- A client that does not finish asking, or takes none of a result, for 30
  seconds is dropped.
- HTTP refuses a web page of another origin.
- HTTP errors give the message and a position, without the list of names.

## In your program

The server is the `nql-serve` library. It takes a session, so it serves whatever
you opened in it:

```rust ignore
let server = nql_serve::serve(Arc::new(session), nql_serve::ServeOptions::default())?;
server.run();
```
