# Packages spike

The report of the packages spike: what was built, the numbered decisions for
the owner to confirm, and what was found. The design is
[PACKAGES_PLAN.md](PACKAGES_PLAN.md). The branch starts from the Rust spike
([SPIKE.md](SPIKE.md)) and merges `explicit-casts` (763f9c6), and with it
`main` at 421bec8.

## Decisions

Each records what was open, the options, the choice and why, and what depends
on it. None is the owner's yet.

**D1. How a package gives data.** Options: a table scan API with a method per
operator (DataFusion, Trino); a lazy value per row (an object that loads its
fields); one interface that gives a value per key. Chosen: the last
(`Reader`), used for whole sources and for links alike. One thing to learn, and
the executor's bulk evaluation turns every link into one batched read. Depends
on it: every package.

**D2. Where laziness lives.** Options: in values (thunks); in the plan. Chosen:
the plan (`LinkNode`). Values stay plain data, a read shows in the plan and can
be optimized, and a recursive type (`commit.parents`) needs no infinite value.

**D3. What `*` and output do with links.** Options: follow one level; show the
key; leave them out. Chosen: leave them out; a link is read only where a query
names it. Following them would load the database for `customers`.

**D4. How conversions between packages are declared.** Options: each pair
(N × M); through a common type; derived from what the types hold. Chosen:
derived from domains. Implicit where every value fits, explicit and checked
otherwise. `numeric` to `u64` is explicit without anyone declaring it.

**D5. Casts between numbers never change a value, except to a float.** So
`1.25::numeric(3,1)` fails where Postgres rounds. It follows `casts.md`, where
`0.5::int` fails.

**D6. Literals.** Agreed in the packages discussion: resolved by context.
Chosen mechanism: a literal is a domain of one value and takes the type of the
other operand when that type holds it; a text literal also becomes a date,
timestamp, enum or uuid where one is expected. Alone it is `int`, `float` or
`text`.

**D7. Arithmetic type.** `int4 + int4` could be `int4` (Postgres, may overflow),
or wider. Chosen: each type names the type it widens to, and arithmetic and
`sum` are done there: `int4 + int4` is `int8`. Narrowing back is an explicit
cast.

**D8. A cast and the errors its value holds** (open in the type catalog session:
(a) the cast fails on any error value its value holds; (b) only on one it
reads). Chosen: whatever the Python on `explicit-casts` does, so that
conformance holds; the recommendation stays with (b).

**D9. Naming package types in a query.** `x::postgres.numeric` parses as
`(x::postgres).numeric` (`casts.md`). Options: change the grammar; bare names;
parentheses. Chosen: `x::(postgres.numeric)`, and names the configuration gives
(`types: {money: "postgres.numeric(10,2)"}`). Bare package names were dropped in
review: Postgres has types called `name`, `date` and `path`, which would capture
fields of a dynamic value, and loading a second package would break a query.

**D10. What one unnamed input binds.** `it`; and when the input is one struct (a
database, a repository, a JSON object), its fields as names. A list binds only
`it` (and the file's name): were its fields names too,
`group(it, by: {region}).{region, t: sum(amount)}` would silently give the grand
total in every group.

**D11. `bang-is-a-cast` f8174dd left out.** It conflicts with `explicit-casts`,
which was built on the commit before it, and only polishes wording and an
internal helper.

**D12. A filter's condition stays `bool`.** `customers[country = "DE"]` over a
nullable column is an annotation error today, by a deliberate rule
(`filter.md`). In a database most columns are nullable, so this is met in almost
every first query. Kept, as the spike should not bend a core rule; **the
strongest language question the spike raises**.

**D13. JSON without a schema is `dynamic`,** as decided for semi-structured
data; `infer: true` reads the file first and gives it a type, with `dynamic`
where rows disagree.

**D14. Types with links are compared by their stored fields,** not their names:
two databases may both have a `customers` with different columns.

**D15. A reader yields rows, each with the index of its key,** not a value per
key. It is what SQL and files give, it streams, and the session builds the lists.

**D16. `group` and links.** A field the key carries is dropped from `value`
(`group.md`); a link that needs it goes too. `by: {customer}` groups by a link's
row.

## What writing the packages taught about the API

Collected from each package's author as it was written.

**git.** Easy: records with links to themselves, keyed batches, pruning fields.
Awkward: a type that links to itself is a reference cycle, so each `open` leaks
its types and handles (the source should own the links); an optional list link
cannot tell null from empty; `accept` gives one verdict for a whole request.
libgit2's rename detection differs from git's in 4 of 400 commits, so git's was ported.

**JSON, CSV, Rust.** Easy: options read into the package's own struct with
unknown names refused; streams are iterators; `testing::read` checks every row
against its type. Asked for, and added to the API: what the session knows
(`Context`), a file written beside its target and renamed (`AtomicFile`), keys that hash
(`ValueKey`), a cancelled read that is an error.

**Arrow and Parquet.** The mapping by domain and storage writes any package's
types: a `postgres.numeric(10,2)` is a `Decimal128(10,2)` with no code that knows
both. Asked for: a verdict per part of a request; an order that a type may lack,
as text order is wrong for durations (added: opaque types have none).

**SQLite and Postgres.** Foreign keys as links needed no new API. Half the
work is saying no: what SQL and NQL compute differently (NaN, collations, `char(n)`,
overflow, division by zero, SQLite's typing) is refused, and a differential test
over generated requests decides. Asked for: state that lives as long as a run (one
snapshot for all reads of a query), and links that do not keep their target alive.
