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
parentheses. Chosen: bare names where they are unique, `x::(postgres.numeric)`
always. No grammar change.

**D10. What one unnamed input binds.** `nq 'QUERY' FILE` runs `FILE | QUERY`: the
input is `it`, and its fields are in scope. Several inputs, or named ones, are
names. It is an existing rule (`|`), not a new one.

**D11. `bang-is-a-cast` f8174dd left out.** It conflicts with `explicit-casts`,
which was built on the commit before it, and only polishes wording and an
internal helper.
