# Packages spike: the `nq` command

`nq` queries anything a package can open. It is the session (`nql::session`) with the
packages of this repository, a configuration file and an output.

```
nq QUERY [INPUT…] [-o OUTPUT]      run a query
nq schema [INPUT…]                 what there is to query: names, fields, links
nq explain QUERY [INPUT…]          the plan, with what each source is asked to do
nq packages [NAME]                 the packages, their options and types
nq functions [NAME]                the functions, each with an example
nq serve [INPUT…]                  answer queries over the Postgres protocol
nq                                 an interactive prompt, on a terminal
```

**INPUT** is a location: a path, `-` for standard input, or a URL. `name=LOCATION` names it.
The package follows from the scheme, the extension or what is there (a directory with
`.git`); `package:LOCATION` (`git:.`, `json:data.txt`) says it. Options of a package are written
after it as a query string, `sales.csv?delimiter=;`, or `-O name=value` for the input before it.

**One unnamed input is `it`**, and when it is one struct (a repository, a database, a JSON
object) its fields are names too. Each input is also a name, its file's stem (`sales`). With
no input and a configuration, its sources are the names. With no input, no configuration and
something piped in, standard input is `it`.

**`nq.yaml`** is looked for in the working directory and its parents; `--config FILE` names
another, `--no-config` none. Its paths are relative to it. `${NAME}` is an environment variable,
which is where passwords belong. A source is opened only when a query names it.

```yaml
sources:
  shop: postgres://localhost/shop
  repo: {package: git, path: .}
types:
  money: postgres.numeric(10,2)
links:
  repo.commit.deploys: {to: shop.deploys, on: {sha: commit}}      # all that match
  shop.orders.release: {to: repo.tags, on: {version: name}, one: true}
queries:
  big_orders: shop.orders[total > 100]
sinks:
  report: {package: parquet, path: out/report.parquet}
```

**Output** is JSON, laid out so that whatever fits in the width is on one line, the same on a
terminal and in a pipe. `-t FORMAT` chooses another: `ndjson`, `csv`, `table`, `raw` (texts without
quotes, one per line). `-o OUTPUT` is a location, whose package follows from its extension, or a
sink of the configuration: `-o out.parquet`, `-o report`,
`-o 'postgres://localhost/shop?table=summary'`.

**`--arg name=text`, `--json-arg name=JSON`** bind values. `--type` prints the result's type.
`--follow` keeps reading what is appended. `-f FILE` reads the query from a file. `--time` says
where the time went.

**Errors** go to standard error with the place in the query, and the exit code says whose
fault it is: 1 a source or a sink failed, 2 the query is wrong, 3 the query failed while running.
