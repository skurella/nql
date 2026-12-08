---
type: direction
title: "Type catalog and casts"
summary: "Declare the primitive types and their conversions in a type catalog; implicit and explicit casts are one LQP node."
date: "2026-12-05"
updates:
  - ../language/primitives.md
  - ../language/operators.md
  - ../language/resolving-optional-values.md
  - ../language/casts.md
  - ../language/lists.md
  - ../implementation/lqp.md
---

# Type catalog and casts

The direction for declaring primitive types and the conversions between
them, for implicit casts that the LQP builder inserts, and for explicit
casts that a query writes. It records the goal, the decisions taken so far,
the questions left open and the pull requests that implement it, so that
the work can resume from this document alone. It is a direction, not the
spec: each pull request that implements a part of it changes
the language pages, and its tests check their examples.

**Decided** marks a decision the owner took; each can be revisited.
**Recommended** marks a proposal the owner has not answered. **Open** marks
a question still being discussed. Each decision also says whether it is
**language** semantics, which the spec states; a property of the
**default type catalog**, which another type catalog may declare
differently; or an **implementation** choice, which the spec does not
state.

## Goal

Today the int/float mix is special-cased in several places on `main`:

- each operator and aggregate has a typing function in
  `python/nql/functions/builtins.py` that lists the int/float mixes it
  accepts, and one implementation for both, where Python converts a mixed
  pair without the plan showing it;
- `??` records a `to_float` flag on its `CoalesceNode`, and the executor
  converts an int itself.

The goal is to replace these with one mechanism:

1. A **type catalog** declares the primitive types, the conversions between
   them and the type each literal form takes.
2. Operators and aggregates are declared by **signatures**. The builder
   chooses a signature for each call and inserts an **implicit cast** where
   an operand must be converted, so `??` needs no `to_float`.
3. A query can write an **explicit cast**, `x::T`, between primitives.
4. Implicit and explicit casts are one LQP node. The semi-structured design
   (`docs/2026-11-28 semi-structured.md` on branch `semi-structured-design`,
   #138) adds a type `dynamic`, for values whose shape is known only when
   the query runs, such as parsed JSON. Its casts of dynamic values extend
   this node instead of building a second mechanism.

This is a first step towards the packages direction (branch
`claude/laughing-ramanujan-luv7ni`, `docs/2026-11-22 packages.md`), where
types other than `bool` come from packages. Here there is one type catalog,
without package names. Decision 1 departs from that document's recommended
(not agreed) rule that a conversion be implicit only when it never fails
and loses nothing: `int -> float` loses precision above 2^53.

## Sample data

Every example uses these values. They are the casts catalog of
`python/tests/catalogs.py`.

```
rows   : list(struct{name: text, mark: int, weight: float, bonus: int?, code: text})
rows   = [ {name: "Ann", mark: 7, weight: 0.5, bonus: 2,    code: "12"},
           {name: "Bob", mark: 8, weight: 1.5, bonus: null, code: "x"} ]

big    : int                      big = 9007199254740993     -- above 2^53: no float holds it exactly

zs     : list(int?)?              zs  = [1, null]            -- an optional list of optional ints
zn     : list(int?)?              zn  = null                 -- the same type, the list itself null
ys     : list(int)?               ys  = [1, 2]               -- an optional list of ints
xss    : list(list(int))          xss = [[1, 2], [3]]

posts  : list(struct{title: text, tags: list(text)})
posts  = [ {title: "p1", tags: ["x", "y"]}, {title: "p2", tags: ["y"]} ]

visits : list(struct{id: int, a: struct{b: struct{c: float?}?}?})
visits = [ {id: 1, a: {b: {c: 1.5}}},  {id: 2, a: null},
           {id: 3, a: {b: null}},      {id: 4, a: {b: {c: null}}} ]
```

Results marked "on `main`" were run. The others follow the rules below.
Examples that name a dynamic value, `d` or `events`, refer to the JSON
data of the semi-structured notes.
Steps on an optional value, such as `zs.(it::float?)` and
`visits.(it.a.b.c!)`, follow [optional values](../language/optional-values.md#steps-on-an-optional-value) but are rejected on `main`
("steps on an optional value are not supported yet") until #135 lands.

## Components (implementation)

### Type catalog

The type catalog holds:

- **the primitive types other than `bool`.** `bool` is declared by the
  language itself, because a filter predicate needs it. The default type
  catalog, used by the test catalogs and the playground, declares `int`,
  `float`, `text` and `timestamp`: the types that exist today.
- **the conversions** between primitives (below).
- **the type of each literal form**: `3` is an `int`, `3.0` a `float`,
  `"three"` a `text`.

It sits beside the two catalogs that exist today: the `SchemaCatalog`, the
data a query can name, and the `FunctionCatalog`, the functions and
operators. The LQP builder reads all three. The signatures of operators and
aggregates stay in the `FunctionCatalog`.

### Conversion

A conversion is a declaration in the type catalog that a value of one
primitive can become a value of another, with the function that does it.
Every conversion is either **declared implicit**, so the builder may insert
it, or used only by explicit casts. The semi-structured work adds
conversions from and to `dynamic`; none of them is implicit.

### Cast node

`CastNode` is the one LQP node for every cast. It holds:

- `operand`, the LQP node whose value is converted;
- `target`, an `NqlType` for one element of the operand;
- `cast_if`, whether a value that does not convert gives null instead of an
  execution error.

The node is pointwise, which implicit casts need (`avg` of a list of
ints). It converts each element of the operand through the conversion the
type catalog declares for the pair (operand element type, target element
type), and a null list gives null. A null element gives null where the
output is optional: with an optional target, or with `cast_if`, which makes
the output optional (`x::?T` keeps the target `T`). Otherwise the element
must not be optional (decision 5). An explicit cast names the whole value's
type (decision 7); the builder checks that its list levels and their `?`
match the operand's and keeps the element type as `target`. On a list,
`::?` gives null for the whole list, not per element, so roadmap item 5
adds to the node the level at which `::?` gives null. The fields are those
of the cast node on branch `semi-structured-prototype`, so that the
prototype's casts of dynamic values can become uses of this node; there
`target` may also have list levels of its own, below one element, for a
dynamic value cast to a list.

A value that does not convert, under `cast_if` false, gives an error value,
as any failing operation does since #144 ("Errors are values"): it raises
only if the query result needs it, so `rows[false].(code::int)` is `[]`.

An **implicit cast** is a `CastNode` the builder inserts, as it inserts a
`LiftNode` today: `cast_if` false, a primitive target, optional where the
operand's element is. An **explicit cast** is one the query writes.

### Signature

A signature declares an operator or aggregate for one list of parameter
element types: the parameter types, the result element type and the
implementation. [Operators](../language/operators.md) already describes the operators by their
element signatures; the change makes the declaration match that
description. The default signatures, as element types (whether a result is
optional is decided as today, for example `min` of an empty list):

```
+ - * %      (int, int) -> int        (float, float) -> float
/            (int, int) -> float      (float, float) -> float
//           (int, int) -> int
< <= > >=    (int, int) -> bool       (float, float) -> bool
= !=         (int, int) (float, float) (text, text) (bool, bool) -> bool
unary -      (int) -> int             (float) -> float
not and or   over bool
sum min max  list of int -> int       list of float -> float
avg          list of float -> float
any all      list of bool -> bool
```

- `/` keeps a signature for two ints, so that it keeps `main`'s results:
  an int divided by an int is exact division on `main`. Casting first would change it: `big / 3` is
  `3002399751580331.0` on `main`, and `3002399751580330.5` after a cast.
- `avg` has no int signature: `avg` of ints gets an implicit cast to
  float, which gives the same result as `main`, where `avg` adds ints into
  a float.
- `count`, `group`, `flatten`, `??`, `has_value` and `!` keep their own
  typing: they take lists and structs as elements, or test whether a value
  is present. `count` gives the catalog's `int`; which number type the
  language itself should give it is left open by the packages notes.

### Choosing a signature

For a call of an operator or aggregate, the builder compares the argument
element types, with `?` removed, to the signatures:

```
fits = the signatures each argument meets as is,
       or by one conversion declared implicit
keep those that need the fewest conversions in total
one  -> insert an implicit cast on each argument that differs
none -> annotation error, as today
several -> annotation error: cast an operand (decision 10)
```

An exact match needs no conversion, so it wins: `1 + 2` takes
`(int, int)`, not `(float, float)`. A chain of implicit conversions is not
followed; a type catalog that wants `int8` to reach `float` through `int`
declares `int8 -> float` itself, so the plan holds one cast.

`x ?? fallback` uses the same idea: if one side's element type converts to
the other's by a conversion declared implicit, the builder casts that side;
otherwise the two element types must be equal, as on `main`.

## Decisions

1. **`int -> float` is declared implicit (Decided, default type
   catalog).** It keeps every mixed query that works on `main`. Results change for comparisons
   between an int above 2^53 and a float (for `big`, which rounds down,
   `=`, `!=`, `<=` and `>`), and for the sum of an empty list of floats:

   | Query | On `main` | With implicit casts |
   | --- | --- | --- |
   | `big = 9007199254740992.0` | `false` | `true`: `big` is rounded to a float first |
   | `big <= 9007199254740992.0` | `false` | `true` |
   | `sum(rows[false].weight)` | `0`: type `float`, the value an int | `0.0`, as [aggregates](../language/aggregates.md#result-types) specifies |

   The last comes from each signature having its own implementation.
   Rejected alternatives: no implicit conversion, with or without literals
   resolved by context (the packages notes' combination); and comparisons
   declared for mixed int/float pairs, so that they stay exact.

2. **An implicit cast shows as an ordinary cast node (Decided,
   implementation)**, in the LQP text, the plan graph and the playground.
   It carries no flag saying it was inserted, and takes its operand's
   source span. A binary operator still lifts the operand that is one value
   per row of the enclosing context `K` to the other; when that operand is
   the one to cast, it is cast before the operator lifts it, so it is
   converted once per row of `K`. A literal inside a projection is first
   lifted to its context when it is built, as today, so there its cast
   follows that lift. `rows.(weight * 2)`, where the literal is lifted to its
   context first:

   ```
   %2 = literal 2 : int
   %3 = lift %2 to %0 zip_depth 0 : int @ (A,)
   %4 = cast %3 to float : float @ (A,)
   %5 = binary_expr * %1 %4 : float @ (A,)
   ```

   `rows.weight * 2` at top level, where the operator lifts the literal, so
   the cast comes first:

   ```
   %2 = literal 2 : int
   %3 = cast %2 to float : float
   %4 = lift %3 to %1 zip_depth 0 : float @ (A,)
   %5 = binary_expr * %1 %4 : float @ (A,)
   ```

   and `rows.(bonus ?? weight)`, which on `main` prints
   `coalesce %1 %2 to_float True`:

   ```
   %2 = cast %1 to float? : float? @ (A,)
   %4 = coalesce %2 %3 : float @ (A,)
   ```

3. **The conversions of the default type catalog (Decided, default type
   catalog).**
   Rows are the source, columns the target; "-" means no conversion, so
   `x::T` and `x::?T` are annotation errors. A conversion keeps the value,
   up to the target's precision, or fails.

   | From \ to | `int` | `float` | `text` | `bool` | `timestamp` |
   | --- | --- | --- | --- | --- | --- |
   | `int` | itself | declared implicit | decimal digits | - | - |
   | `float` | only without a fraction; infinity and NaN fail | itself | always with a fraction or an exponent; infinity and NaN fail | - | - |
   | `text` | an ASCII integer, spaces around it ignored | an ASCII number, spaces around it ignored | itself | `"true"` or `"false"` | ISO 8601 |
   | `bool` | - | - | `"true"` or `"false"` | itself | - |
   | `timestamp` | - | - | its text | - | itself |

   `float -> int` fails on a fraction rather than rounding; rounding belongs
   to functions such as `floor` and `round`, which do not exist yet.
   `1.0::text` is `"1.0"`, and `"-3"::int` is `-3`: text may carry a sign.

4. **Cast syntax (Decided, language).**
   - `x::T` raises where a value does not convert.
   - `x::?T` gives null where a value does not convert, and for a null
     value. Its type is `T?`; `x::?T?` means the same.
   - `::` and `::?` are postfix operators with the precedence of a step
     and, like `!`, take everything before them: `mark::float + 1` is
     `(mark::float) + 1`, and `rows.bonus::float?` is
     `(rows.bonus)::float?`, an annotation error by decision 7.
   - A shorthand field takes the cast operand's name: `{mark::text}` is
     `{mark: mark::text}`, as `{bonus!}` is `{bonus: bonus!}` on `main`.

5. **Casts from an optional value (Decided, language).** A cast to a type
   that is not optional needs a value that is not optional; write `!`
   first. `x::T?` and `x::?T` accept an optional value. [Casts](../language/casts.md)
   already specifies this; `::?` and the
   `code::int?` row are new.

   | Query | Result |
   | --- | --- |
   | `rows.(bonus::float)` | annotation error: `bonus` is optional; write `bonus!::float` or `bonus::float?` |
   | `rows.(bonus!::float)` | raises on Bob's row |
   | `rows.(bonus::float?)` | `[2.0, null]` |
   | `rows.(bonus::?float)` | `[2.0, null]` |
   | `rows.(code::int?)` | raises on Bob's row: `?` admits null, not text that does not convert |
   | `rows.(code::?int)` | `[12, null]` |

   This answers the semi-structured notes' assumption that a cast asserts
   (`x::T` raising on null) the other way: there, every field read of a
   dynamic value is optional, so the notes' `events.(it.id::int)` becomes
   `events.(it.id!::int)`.

6. **`!` takes everything before it (Decided, language)**, as on `main`:
   like `??` and `has_value`, it tests the outermost `?` of its operand.
   `x!` gives `x`, or an execution error where `x` is null. It keeps the
   precedence of a step, so that a path or a cast can follow it
   (`bonus!::float`).

   | Query | Result |
   | --- | --- |
   | `rows.bonus!` | annotation error on `main`: the list `rows.bonus` is never null; write `rows.(bonus!)` |
   | `zs!` | `[1, null]` on `main`: tests the list `zs` |
   | `visits.(it.a.b.c!)` | raises: visits 2, 3 and 4 each have a null on the path |
   | `visits.(it.a.b.(c!))` | raises on visit 4; visits 2 and 3 give null there |

   A filter groups differently on purpose: after #142, `posts.tags[it = "y"]`
   filters each post's `tags` (`[["y"], ["y"]]` on `main`), because a filter
   is a step, while `!` tests whether a value is present.

7. **A cast names the type of the whole value (Decided, language).** A cast
   never converts the elements of a list on its own: on a list, the target
   is a list type with the same list levels, each `?` included. Elements
   are converted through a projection, `zs.(it::float?)`. A cast states
   the shape of the data, not only a conversion for an operation. As in
   Postgres, DuckDB and Spark SQL (`::bigint[]`, `CAST(x AS ARRAY<DOUBLE>)`).

   | Query | Result |
   | --- | --- |
   | `zs::list(float?)?` | `[1.0, null]` |
   | `zs::float?` | annotation error: `zs` is a list |
   | `zs::list(float?)` | annotation error: `zs` is optional; write `zs!::list(float?)` |
   | `zs.(it::float?)` | `[1.0, null]` |
   | `rows.code::?int` | annotation error: `rows.code` is a list; `rows.(code::?int)` is `[12, null]` |
   | `rows.code::?list(int)` | null: `"x"` does not convert, so the whole list fails |
   | `xss::list(list(float))` | `[[1.0, 2.0], [3.0]]` |
   | `xss::list(float)` | annotation error: two list levels, not one |

   Rejected alternatives: the target names the element type and the cast
   is pointwise, as numpy's `astype` and NQL's unary operators (`-xss`);
   and the target names the type of each immediate element. This reverses
   [casts](../language/casts.md), where a cast to `T?` works "per element over a list",
   and the semi-structured notes' "A cast applies to each element of its
   operand": there `events::struct{id: int}` becomes
   `events::list(struct{id: int})`. Implicit casts are unaffected: the
   builder inserts them where a signature needs them.

8. **A list type is written `list(T)` (Decided, language).**

   `list(float?)?`, the spelling of [lists](../language/lists.md) and the semi-structured
   prototype, rather than `float?[]?`, or both.

   | Type | `list(T)` | `T[]` |
   | --- | --- | --- |
   | a list of optional floats | `list(float?)` | `float?[]` |
   | an optional list of optional floats | `list(float?)?` | `float?[]?` |
   | a list of lists of ints | `list(list(int))` | `int[][]` |

   **In other languages.** Postgres, DuckDB, TypeScript and C# write lists as
   `T[]` (C#: `int?[]?` with nullable reference types). BigQuery writes
   `ARRAY<T>`, Kotlin `List<T>`, Python `list[T]`; most of these use a named
   form for their other parametric types, as DuckDB does with `MAP(K, V)`.

   - `list(T)` has the form of the other parametric types the packages notes
     expect, such as `map(K, V)`, and of `struct{…}`, and cannot be confused
     with a bracket. It is longer, and nested lists stack parentheses.
   - `T[]` is short and familiar to Postgres users, and each `?` follows what
     it makes optional. But `[` after a cast can also start a filter:
     `x::int[]` and `x::int[it > 0]` are told apart only by whether the
     brackets are empty, and the planned indexing `[n]` on ordered tables
     ([slices](../language/slices.md)) would add a third reading.
   - Both: Postgres habits work, but a query and its plan text may spell one
     type two ways.

   `list(T)` only. By decision 7, every explicit cast of a
   list writes a list type, so this is needed for roadmap item 5. The owner
   plans to describe whether a list's order must be preserved, as for a SQL
   table, by a property of `list` of the same kind as the order of a
   `desc` or `collate` key, rather than by a second collection type such as
   `table` beside `ordered_table` ([ordering](../language/ordering.md)). `list(T)` can
   then take that property as a further argument if it belongs in the type;
   `T[]` has no place for one. Brackets then mean values only: list literals,
   filters and indexing.

9. **List literals are written `[1, 2, 3]` (Decided, language; not in this roadmap).**

   `[1, 2, 3]`. A filter or index `[…]` follows an expression, while a
   literal starts one, as in Python and JavaScript: `[1, 2, 3][it > 1]` is
   `[2, 3]`.

   - The element type is the common type by implicit conversions:
     `[1, 2.5]` is `[1.0, 2.5]`, of type `list(float)`; `[1, "a"]` is an
     annotation error.
   - `[]` has no element type of its own and needs a cast: `[]::list(int)`.
     A type from context, as in `ys ?? []`, can come later without changing
     a query that works.
   - Each element is evaluated in the enclosing context `K`, and the literal
     mints a fresh alignment for its elements: `rows.([mark, bonus ?? 0])` is
     `[[7, 2], [8, 0]]`.
   - Its order is the written order.

10. **A tie between signatures is an annotation error (Decided,
    language)**: several fit with the same fewest conversions (decision
    11). This cannot happen with today's types. With a later
    `decimal` and both `int -> float` and `int -> decimal` implicit,
    `avg(rows.mark)` would match `avg` on `list(float)` and on
    `list(decimal)`; the query then casts its argument. `1 + 1.5`, with
    `1.5` a decimal literal, is not ambiguous: only `(decimal, decimal)`
    applies. Rejected: a preference the type catalog declares, as Postgres
    prefers `double precision`; it can still be added later without
    changing a query that works.

11. **A signature is chosen by fewest conversions (Decided, language).**
    As in "Choosing a signature": one implicit conversion at most per
    argument, no chains, and an exact match wins because it needs none.
    Rejected: an exact match first, then any signature that fits (the same
    results for the default type catalog, but two rules); and following
    chains of implicit conversions (a chain of casts in the plan, and a
    result that can depend on which chain is taken).

## Open questions

### Exact text forms (Open, decided in roadmap item 5)

Which spellings the conversions from text accept: whether `"inf"`, `"nan"`
and `"1e3"` convert to `float` (the reverse fails on infinity and NaN);
whether `"+5"`, `"007"` and `"1_000"` convert to `int`; whether `"True"`
converts to `bool`; and whether `timestamp -> text` writes ISO 8601, so that
it converts back.

### `!` on a dynamic path (Open, recorded for #138, not asked here)

A dynamic path such as `d.items.v` reads through JSON arrays and gives one
dynamic value, so `d.items.v!` tests only that value, not each `v` inside
it.

## Roadmap

Each item is one pull request, in this order.

Items 1 to 3 have landed (#152, #154, #156), and the first part of item 4
(#162: conversions and choosing a signature, with nothing calling them yet).

1. **Test data and `querydiff` for floats.** The sample data above becomes
   a test catalog, and `python/tools/querydiff.py` generates float fields,
   mixed int/float queries and ints above 2^53, so that the later pull
   requests can show their differences.
2. **Primitives are declared in a type catalog.** A refactor with no change
   to any query: the default type catalog, literal types read from it, and
   the formatters, tooling and web reading type names from it. It compares
   the playground's outputs (plan text, plan graph, types, results, errors)
   for every query in `python/tests` and the web examples before and after,
   and `querydiff compare origin/main` on the corpus and generated queries
   shows no difference.
3. **Operators and aggregates are declared by signatures.** A refactor:
   today's int/float mixes are declared as signatures of their own, sharing
   today's implementations. The same comparison as item 2, and
   `querydiff compare origin/main` on the corpus and generated queries
   (empty lists and every depth included), show no difference, and no
   query moves between success and error.
4. **Implicit casts.** The pointwise `CastNode` (its `cast_if` always false
   until item 5), the
   conversion `int -> float`, choosing a signature, one
   implementation per signature, `??` through an implicit cast without
   `to_float`, the display, and the language and implementation pages. It
   reports the changes under decision 1 with `querydiff` on the corpus and
   generated queries, and asks the owner to confirm the plan graph and
   playground rendering.
5. **Explicit casts between primitives.** `x::T` and `x::?T`, decisions 3 to
   5, 7 and 8, the plan text of `::?` for the
   owner to confirm, [casts](../language/casts.md),
   and the language tour, the Language page's planned features and the
   landing roadmap on the site. `querydiff compare origin/main` on the
   corpus and generated queries shows no existing query changing, and its
   generator gains casts on optional and list operands. Its examples on
   optional values need #135.

The semi-structured work then adds `dynamic` and its conversions to the
type catalog and `CastNode`.

## Not in scope

- **Literals resolved by context**, agreed in the packages notes. With
  `int -> float` implicit it changes no result; it becomes necessary with a
  second type for a literal form, such as `decimal`.
- **Package names, traits, laws and coherence.** There is one type catalog.
- **The number type `count` gives.** It stays the default type catalog's
  `int`; the packages notes leave the language's own number type open.
- **Casts to `struct{…}`, and conversions to and from `dynamic`.** The
  semi-structured work adds them to the same type catalog and `CastNode`.
- **An implicit cast of a dynamic argument**, such as the semi-structured
  notes' deferred `count(doc)` meaning `count(doc::list(dynamic))`. No
  conversion from `dynamic` is declared implicit.
- **List literals**, decided in decision 9.
- **New types** such as `date` or `decimal`.
- **Ints beyond the range of a float**, an edge case left for later.
