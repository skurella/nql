# nq: NQL for JSON

`nq` queries a JSON file with NQL, the way `jq` does with its own language.
It's a prototype of the semi-structured data design in
[`docs/2026-11-28 semi-structured.md`](../docs/2026-11-28%20semi-structured.md)
(draft PR #138): the `dynamic` type, casts, and steps over JSON whose shape
isn't declared.

## Setup

From this directory (`nq/`), with [uv](https://docs.astral.sh/uv/) installed:

```sh
alias nq='uv run -q --project ../python nq'
nq --help
```

Every example below runs as written from `nq/`. A test
(`python/tests/dynamic/test_readme.py`) runs each one and checks its output.

```
nq --json FILE 'query'     # a JSON file
nq --jsonl FILE 'query'    # one JSON value per line, read as one array
cat FILE | nq 'query'      # standard input
  -c          print JSON on one line
  -r          print text without quotes, and a list one element per line
  --type      print the query's type instead of its result
  --plan      print the query's plan
  --arg NAME TEXT / --argjson NAME JSON    bind a name to a dynamic value
```

The document is bound as `it`, and also as `doc` for places where `it`
names something else, such as inside a struct literal `{...}`. A JSON
array is a list of dynamic values. Anything else is one dynamic value, and
its fields can be written as bare names: `orders.id` for `doc.orders.id`.

## A tour, on one irregular file

[`examples/events.json`](examples/events.json) has a field that is a
number in some rows and text in others, one that is sometimes missing, and
one that is sometimes a list:

```json
[
  {"id": 1, "user": {"name": "Ann", "age": 34},   "tags": ["new", "vip"], "amount": 10},
  {"id": 2, "user": {"name": "Bob"},              "tags": "vip",          "amount": "12.5"},
  {"id": 3, "user": null,                                                 "amount": null},
  {"id": 4, "user": {"name": "Cy", "age": "41"},  "tags": [],             "amount": [3, 4]}
]
```

**Navigate freely.** A field of a dynamic value is `dynamic?`. A missing
field and a JSON null are both null, and so is a field read from a number
or a text.

```console
$ nq --json examples/events.json -c 'it.user.name'
["Ann","Bob",null,"Cy"]
$ nq --json examples/events.json -c 'it.user.age'
[34,null,null,"41"]
$ nq --json examples/events.json -c 'it[has_value(tags)].id'
[1,2,4]
```

**Cast before you compute.** Operators, aggregates and functions don't take
a dynamic value. `x::T` converts each element to `T` and raises on null or
on a value that doesn't convert. `x::?T` gives null in both cases. A cast
converts, so `"41"::int` is `41`.

```console
$ nq --json examples/events.json -c 'it.(amount + 1)'
nq: operator '+' takes no dynamic operand; cast it first

1 | it.(amount + 1)
  |     ^^^^^^^^^^
$ nq --json examples/events.json -c 'it.(user.age::int)'
nq: cannot cast null to int
$ nq --json examples/events.json -c 'it.(user.age::?int)'
[34,null,null,41]
$ nq --json examples/events.json -c 'sum(it.(amount::?float ?? 0.0))'
22.5
```

**Cast once, then everything is typed.** After a cast, a result has a
static type, and the rest of NQL applies: `group`, aggregates, nested
lists.

```console
$ nq --json examples/events.json -c 'it.{id::int, name: user.name::?text}'
[{"id":1,"name":"Ann"},{"id":2,"name":"Bob"},{"id":3,"name":null},{"id":4,"name":"Cy"}]
$ nq --json examples/events.json --type 'it.{id::int, name: user.name::?text}'
{id: int, name: text?} @ (A,)
$ nq --json examples/events.json -c 'it[(amount::?float ?? 0.0) > 10.0].{id::int}'
[{"id":2}]
```

**Steps look inside a JSON array, and the result stays one value.** A step
on a dynamic value runs per element when the value is an array, and once
otherwise. The result is again one dynamic value, so the same query
handles `tags` as a list, a single text, missing or empty:

```console
$ nq --json examples/events.json -c 'it.(tags.(it::text))'
[["new","vip"],"vip",null,[]]
```

As on a typed path, a step after a field binds the elements of each field
value; in parentheses, it binds the elements of the whole path:

```console
$ nq --json examples/events.json -c 'it.amount.(it::?float)'
[10.0,12.5,null,[3.0,4.0]]
$ nq --json examples/events.json -c '(it.amount).(it::?float)'
[10.0,12.5,null,null]
```

A JSON array becomes a list NQL can count or aggregate only through a cast
to `list(T)`:

```console
$ nq --json examples/events.json -c 'it.{id::int, vip: count(tags::?list(text)[it = "vip"]) ?? 0}'
[{"id":1,"vip":1},{"id":2,"vip":0},{"id":3,"vip":0},{"id":4,"vip":0}]
```

Row 2's `"vip"` is a text, not a list, so `::?list(text)` gives null there.
How to treat a value that is a list in some rows and a single value in
others is an open question (see the end of this README).

**Objects used as maps.** `entries(x)` lists a dynamic object's fields as
`{key, value}`:

```console
$ nq --json examples/events.json -c 'it.(entries(user).key)'
[["name","age"],["name"],null,["name","age"]]
```

## Recipes

### GitHub-like issues

[`examples/issues.json`](examples/issues.json): `labels` is a list of
objects, a list of texts, empty, or a single object; `comments` is a
number, a text or null; `pull_request` appears only on pull requests.

```console
$ nq --json examples/issues.json -c 'it[state::text = "open"].number'
[101,103,104]
$ nq --json examples/issues.json -c 'it.{number::int, author: user.login::text, assignee: assignee.login::?text}'
[{"number":101,"author":"maria","assignee":"li"},{"number":102,"author":"li","assignee":null},{"number":103,"author":"docs-bot","assignee":null},{"number":104,"author":"sam","assignee":"maria"},{"number":105,"author":"maria","assignee":"li"}]
$ nq --json examples/issues.json -c 'it.(labels.(name::?text ?? it::?text))'
[["bug","good first issue"],["enhancement"],[],["bug","performance"],"enhancement"]
$ nq --json examples/issues.json -c 'it[has_value(pull_request)].{number, merged: pull_request.merged::bool}'
[{"number":102,"merged":true},{"number":105,"merged":false}]
$ nq --json examples/issues.json -c 'it.{number::int, reactions: sum(entries(reactions).(value::int)) ?? 0}'
[{"number":101,"reactions":8},{"number":102,"reactions":2},{"number":103,"reactions":0},{"number":104,"reactions":20},{"number":105,"reactions":0}]
```

Comments per author: cast the fields you need, then group the typed rows.

```console
$ nq --json examples/issues.json 'group(it.{author: user.login::text, comments: comments::?int ?? 0}, by: {author}).{author, issues: count(value), comments: sum(value.comments)}'
[
  {
    "author": "maria",
    "issues": 2,
    "comments": 4
  },
  {
    "author": "li",
    "issues": 1,
    "comments": 12
  },
  {
    "author": "docs-bot",
    "issues": 1,
    "comments": 0
  },
  {
    "author": "sam",
    "issues": 1,
    "comments": 9
  }
]
```

### A nested document

[`examples/orders.json`](examples/orders.json) is one object, so its fields
are bare names. `items` is a list, or a single object; prices are numbers,
texts or null; `customer` is an object or the text `"guest"`.

```console
$ nq --json examples/orders.json -c 'store'
"Corner Books"
$ nq --json examples/orders.json -c 'orders.items.title'
[["Dune","Emma"],"Ulysses",["Dune","Beloved"],[]]
$ nq --json examples/orders.json -c 'orders.(customer.name::?text ?? customer::?text)'
["Ann","Bob","guest","Ann"]
$ nq --json examples/orders.json -c 'orders.(items[(price::?float ?? 0.0) > 9.0].title)'
[["Dune"],"Ulysses",["Dune"],[]]
$ nq --json examples/orders.json -c 'orders::list(dynamic).{id::text, total: sum(items::?list(dynamic).((price::?float ?? 0.0) * (qty::?int ?? 1))) ?? 0.0}'
[{"id":"A-1","total":26.25},{"id":"A-2","total":0.0},{"id":"A-3","total":9.5},{"id":"A-4","total":0}]
```

In the last query, order A-2's single item is not a list, so its total is
`0.0`: see "A list in some rows, a single value in others" below.

### Log lines

[`examples/logs.jsonl`](examples/logs.jsonl), one JSON object per line.
`duration_ms` is a number, a text, or missing; `error` is an object or a
text.

```console
$ nq --jsonl examples/logs.jsonl -c 'it[level::text = "error"].{msg, error: error.type::?text ?? error::?text}'
[{"msg":"GET /orders","error":"Timeout"},{"msg":"POST /login","error":"bad password"}]
$ nq --jsonl examples/logs.jsonl -c 'avg(it[has_value(duration_ms::?float)].(duration_ms::float))'
330.5
$ nq --jsonl examples/logs.jsonl -c 'group(it.{level: level::text}, by: {level}).{level, n: count(value)}'
[{"level":"info","n":4},{"level":"warn","n":1},{"level":"error","n":2}]
$ nq --jsonl examples/logs.jsonl -r 'it[(status::?int ?? 0) >= 500].msg'
GET /orders
```

### package.json

[`examples/package.json`](examples/package.json): `dependencies` and
`scripts` are maps.

```console
$ nq --json examples/package.json -c 'entries(scripts).{name: key, run: value::text}'
[{"name":"build","run":"tsc"},{"name":"test","run":"vitest run"},{"name":"lint","run":"eslint ."}]
$ nq --json examples/package.json -r 'entries(devDependencies).key'
typescript
vitest
eslint
$ nq --json examples/package.json -c '{deps: count(entries(dependencies)), dev: count(entries(devDependencies))}'
{"deps":2,"dev":3}
```

## The rules in one place

| Rule | Example |
|---|---|
| A field of a dynamic value is `dynamic?`. Missing, JSON null, and a field of a non-object all give null. | `it.user.age` |
| `.f` reads through arrays. | `orders.items.title` |
| A step (`.(e)`, `.{...}`, `[p]`) on one dynamic value runs per element of an array, or once, and gives one dynamic value back. | `it.(tags.(it::text))` |
| A step on a list of dynamic values binds each value. | `it.(user.age::?int)` |
| A step after a field binds each field value's elements; in parentheses, the whole path's. | `it.amount.(...)`, `(it.amount).(...)` |
| Operators, aggregates and functions need a cast. | `amount::?float ?? 0.0` |
| `x::T` raises on null or a value that doesn't convert; `x::?T` gives null. Casts convert and apply to each element: to cast each element of an array document, `it.(it::list(int))`, not `it::list(list(int))`. | `"41"::int`, `user.age::?int` |
| A list level comes only from a cast to `list(T)`, or from `entries(x)`. | `tags::?list(text)` |
| A bare name no frame defines is a field of the innermost dynamic element. | `it.{id::int}` |
| `entries(x)` lists a dynamic object's fields. | `entries(scripts).key` |

Cast targets: `int`, `float`, `text`, `bool`, `timestamp`, `dynamic`,
`list(T)`, `struct{name: T, ...}`, each optional with `?`. A struct is
read by field name: extra fields are ignored, and a missing field must be
optional. A keyless field `{id::int}` takes its name from the cast's
operand. A name bound with `--arg` wins over a field of the same name.

## Known gaps

These are open questions for the design, not bugs to fix in this
prototype:

- **A list in some rows, a single value in others** (`tags`, `items`,
  `labels`). Steps handle both, but `::?list(T)` gives null for the single
  value, and there's no way to wrap it in a list.
- **A misspelled name is a null, not an error**, inside any step over
  dynamic values, and at the top level of an object document. This
  includes a static field you misremember: `group`'s rows have no `key`
  field (the key's fields are spliced in), so here `key` is read from the
  document:

  ```console
  $ nq --json examples/orders.json -c 'group(orders::list(dynamic).{id::text}, by: {id}).{id, n: key.name}'
  [{"id":"A-1","n":null},{"id":"A-2","n":null},{"id":"A-3","n":null},{"id":"A-4","n":null}]
  ```

- **An outer field needs a binder inside a nested step.** The innermost
  dynamic element claims a bare name: in `orders.(items.{t: title, o: id})`,
  `id` is the item's. Write `orders.(o => o.items.{t: title, o: o.id})`.
- **`??` evaluates its fallback in every row** on the optional-values
  branch this prototype is built on. So `name::?text ?? it::text` raises
  where `name` is present but `it` isn't text. Write `it::?text`.
- **No `[0]`.** Integer indexing is in a separate open PR.
- **A key that is not a name**, such as `"+1"`, can only be read through
  `entries`.
- **Little to do with text and timestamps**: no concatenation, and no
  comparison other than `=` and `!=`.
- **Run-time errors don't say where**: `cannot cast null to int` names
  neither the cast nor the row.
- **A filter needs `bool`, not `bool?`.** So compare a `::?` result inside
  `?? false`, or default it first:
  `it[(status::?int ?? 0) >= 500]`.
