# Packages spike: the `nq` command

`nq` queries anything a package can open. It is the session (`nql::session`) with the
packages of this repository, a configuration file and an output.

```
nq QUERY [INPUT…] [-o OUTPUT]      run a query
nq schema [INPUT…]                 what there is to query: names, fields, links
nq explain QUERY [INPUT…]          the plan, with what each source is asked to do
nq run [VIEW…]                     keep the views of nq.yaml current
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
views:                                   # what `nq run` keeps current
  big_orders: {to: out/big_orders.ndjson, every: 10s}
  live: {query: big_orders, to: report}
```

**Output** is JSON, laid out so that whatever fits in the width is on one line, the same on a
terminal and in a pipe. `-t FORMAT` chooses another: `ndjson`, `csv`, `table`, `raw` (texts without
quotes, one per line). `-o OUTPUT` is a location, whose package follows from its extension, or a
sink of the configuration: `-o out.parquet`, `-o report`,
`-o 'postgres://localhost/shop?table=summary'`.

**`--arg name=text`, `--json-arg name=JSON`** bind values. `--type` prints the result's type.
`-f FILE` reads the query from a file. `--time` says
where the time went.

## Following

`--follow` keeps the result what the query would give on the inputs so far, until they end or
Ctrl-C. Lines of files and pipes and logs of changes are followed; a source that cannot say
what changes is read once, and a query none of whose sources can change is refused.

- **Rows that only come** (filters and projections over the one file that grows) are written
  as NDJSON as they come, and nothing is held.
- **Any other result** is, on a terminal, a table drawn again in place, at most ten times a
  second, cut to the screen and written whole at the end. In a pipe it is refused: say how.
- **`-t changes`** writes the result's changes on standard output, as the `changes` package
  does, so that `nq --follow it changes:-` holds the same value. Without `--follow` it writes
  the result as a log of one value.
- **`-o PLACE`** keeps a place current. A package that cannot apply changes writes the whole
  file again, at most every `--every` (1s). Nothing is saved: a new run sets the value anew.

A result that is an error says so on standard error, the last good one stays, and following
goes on; ending so, the exit code is 3.

## `nq run`

`nq run` keeps every view of `views:` current, or those named, each on a thread of its own.
A view's query is the query of its name; `query:` names another or holds one. `to:` is a
location, options, or the name of a sink; `every:` is `--every`. A line on standard error
says when a view is up to date and when something is wrong with it; a view that fails leaves
the others running, and the exit code says that one did. `--once` ends each view when its
sources have caught up.

**Errors** go to standard error with the place in the query, and the exit code says whose
fault it is: 1 a source or a sink failed, 2 the query is wrong, 3 the query failed while running.
