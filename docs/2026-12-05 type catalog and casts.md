# Type catalog and casts

The direction for declaring primitive types and the conversions between
them, for implicit casts that the LQP builder inserts, and for explicit
casts that a query writes. It records the goal, the decisions taken so far,
the questions left open and the pull requests that implement it, so that
the work can resume from this document alone. It is a direction, not the
spec: each pull request that implements a part of it changes
`docs/types.md` and `docs/query-language.md`, and its tests check those
examples.

**Decided** marks a decision the owner took; each can be revisited.
**Recommended** marks a proposal the owner has not answered. **Open** marks
a question still being discussed. Each decision also says whether it is
**language** semantics, which the spec states, or an **implementation**
choice, which it does not.

## Goal

Today the int/float mix is special-cased in several places on `main`:

- each operator and aggregate has a typing function in
  `python/nql/functions/builtins.py` that lists the int/float mixes it
  accepts, and one implementation for both, where Python converts a mixed
  pair without the plan showing it;
- `??` records a `to_float` flag on its `CoalesceNode`, and the executor
  converts an int itself;
- a literal's Python type decides its NQL type.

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

Every example uses these values. They are not in the test catalogs yet;
the first pull request of the roadmap adds them as a test catalog of their
own.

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
`visits.(it.a.b.c!)`, follow `docs/types.md` but are rejected on `main`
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

As described here, the node is pointwise, which implicit casts need
whatever the open question on lists decides (`avg` of a list of ints). It
converts each element of the operand through the conversion the type
catalog declares for the pair (operand element type, target element type),
and a null list gives null. A null element gives null where the output is
optional:
with an optional target, or with `cast_if`, which makes the output
optional (`x::?T` keeps the target `T`). Otherwise the element must not be
optional (decision 5). The fields are those of the cast node on branch
`semi-structured-prototype`, so that the prototype's casts of dynamic
values can become uses of this node; there `target` may also have list
levels of its own, below one element, for a dynamic value cast to a list.
Under the other two answers to the open question on lists, `target` is no
longer relative to one element (it is the whole operand's type, or each
immediate element's), and `::?` fails for that whole unit; roadmap item 5
would change the node then.

A value that does not convert, under `cast_if` false, gives an error value,
as any failing operation does since #144 ("Errors are values"): it raises
only if the query result needs it, so `rows[false].(code::int)` is `[]`.

An **implicit cast** is a `CastNode` the builder inserts, as it inserts a
`LiftNode` today: `cast_if` false, a primitive target, optional where the
operand's element is. An **explicit cast** is one the query writes.

### Signature

A signature declares an operator or aggregate for one list of parameter
element types: the parameter types, the result element type and the
implementation. `docs/types.md` already describes the operators by their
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
if a signature's parameter types are exactly the argument types: take it
otherwise the signatures that apply are those where each argument has the
    parameter's type or a conversion to it declared implicit
exactly one applies -> insert an implicit cast on each argument that differs
none applies        -> annotation error, as today
several apply       -> annotation error: cast an operand (Recommended; see open questions)
```

`x ?? fallback` uses the same idea: if one side's element type converts to
the other's by a conversion declared implicit, the builder casts that side;
otherwise the two element types must be equal, as on `main`.

Rules that complete it:

1. An implicit cast goes only on an operand whose element is a primitive,
   never inside a struct.
2. At most one implicit conversion per operand.
3. An implicit cast gives null for a null element, and a null list gives
   null: on `bonus : int?` it produces `float?`.
4. A binary operator still lifts the operand that is one value per row of
   the enclosing context `K` to the other. When that operand is the one to
   cast, it is cast before the operator lifts it, so it is converted once
   per row of `K`. A literal inside a projection is first lifted to its
   context when it is built, as today, so there its cast follows that lift
   (decision 2).

## Decisions

1. **`int -> float` is declared implicit (Decided, language).** It keeps
   every mixed query that works on `main`. Results change for comparisons
   between an int above 2^53 and a float (for `big`, which rounds down,
   `=`, `!=`, `<=` and `>`), and for the sum of an empty list of floats:

   | Query | On `main` | With implicit casts |
   | --- | --- | --- |
   | `big = 9007199254740992.0` | `false` | `true`: `big` is rounded to a float first |
   | `big <= 9007199254740992.0` | `false` | `true` |
   | `sum(rows[false].weight)` | `0`: type `float`, the value an int | `0.0`, as `docs/query-language.md` specifies |

   The last comes from each signature having its own implementation.
   Rejected alternatives: no implicit conversion, with or without literals
   resolved by context (the packages notes' combination); and comparisons
   declared for mixed int/float pairs, so that they stay exact.

2. **An implicit cast shows as an ordinary cast node (Decided,
   implementation)**, in the LQP text, the plan graph and the playground.
   It carries no flag saying it was inserted, and takes its operand's
   source span. `rows.(weight * 2)`, where the literal is lifted to its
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

3. **The conversions of the default type catalog (Decided, language).**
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
     `(rows.bonus)::float?`.
   - A shorthand field takes the cast operand's name: `{mark::text}` is
     `{mark: mark::text}`, as `{bonus!}` is `{bonus: bonus!}` on `main`.

5. **Casts from an optional value (Decided, language).** A cast to a type
   that is not optional needs a value that is not optional; write `!`
   first. `x::T?` and `x::?T` accept an optional value. `docs/query-language.md`
   ("Casts and optional types") already specifies this; `::?` and the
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

## Open questions

### How a cast applies to a list (Open)

By decision 4, a cast applies to the expression before it, so
`rows.code::?int` casts the list `rows.code` and `zs::float?` casts the
list `zs`. The question is what the target names when the operand is a
list. Three alternatives:

- **The target names the type of the whole value.** A cast never converts
  elements on its own: on a list, the target is a list type with the same
  list levels. Elements are converted through a projection, `zs.(it::float?)`.
- **The target names the element type, and the cast is pointwise**, as
  unary operators are on `main`: `-xss` is `[[-1, -2], [-3]]`, `-zs` is
  `[-1, null]` and `-zn` is null. `docs/types.md` already groups casts with
  scalar operators ("carry null") and says a cast to `T?` works "per
  element over a list, and a null list gives null". Under decision 5 the
  elements must not be optional for a target that is not optional; the
  list's own `?` passes through.
- **The target names the type of each immediate element**, the elements a
  projection would visit, and the list's own `?` passes through. Each
  immediate element is converted as a whole
  to `T`: `T` is an element type when the immediate elements are not
  lists, as on `zs`, and a list type when they are, as on `xss`.

```
-- whole value              -- element type, pointwise      -- immediate elements
l::T    T is the type of l   l::T    T is the element type;   l::T    T is the type of each
        as a whole                   each element converts;           immediate element of l;
                                     l's lists are kept               each converts as a whole
```

| Query | Target is the whole value's type | Target is the element type, pointwise | Target is each immediate element's type |
| --- | --- | --- | --- |
| `zs::float?` | annotation error: `zs` is a list | `[1.0, null]`, type `list(float?)?` | `[1.0, null]`, type `list(float?)?` |
| `zn::float?` | annotation error: `zn` is a list | null, type `list(float?)?` | null, type `list(float?)?` |
| `zs::float` | annotation error: `zs` is a list | annotation error: the elements are optional | annotation error: the elements are optional |
| `ys::float` | annotation error: `ys` is a list | `[1.0, 2.0]`, type `list(float)?` | `[1.0, 2.0]`, type `list(float)?` |
| `zs::list(float?)?` | `[1.0, null]` | annotation error: an int is not a list | annotation error: an int is not a list |
| `zs::list(float?)` | annotation error: `zs` is optional; write `zs!::list(float?)` | annotation error: an int is not a list | annotation error: an int is not a list |
| `zs.(it::float?)` | `[1.0, null]` | `[1.0, null]` | `[1.0, null]` |
| `rows.code::?int` | annotation error: `rows.code` is a list | `[12, null]` | `[12, null]` |
| `rows.code::?list(int)` | null: one element does not convert, so the whole list fails | annotation error: a text is not a list | annotation error: a text is not a list |
| `xss::float` | annotation error: `xss` is a list | `[[1.0, 2.0], [3.0]]` | annotation error: each immediate element is a list |
| `xss::list(list(float))` | `[[1.0, 2.0], [3.0]]` | annotation error: an int is not a list | annotation error: an immediate element is a list of ints, not of lists |
| `xss::list(float)` | annotation error: two lists, not one | annotation error: an int is not a list | `[[1.0, 2.0], [3.0]]` |
| `rows::float` | annotation error: `rows` is a list | annotation error: a struct does not convert to a float | annotation error: a struct does not convert to a float |

**In other languages.** Postgres and DuckDB name the whole value's type:
an integer array is cast with `::bigint[]` or `CAST(x AS BIGINT[])`, and
casting it to `bigint` is an error. Spark SQL does the same
(`CAST(x AS ARRAY<DOUBLE>)`). numpy and pandas name the element type:
`a.astype(float)` converts every element of an n-dimensional numpy array, and pandas' `astype` every value of a column. NQL's
own unary operators behave like numpy here. The two keep the nesting in
different places: SQL array types carry it in the type name, while numpy
keeps the element type (`dtype`) apart from the shape, as `NqlType` keeps
the element apart from the cardinality. No language in common use was found
whose cast converts each element one level in.

**For the element type, pointwise:** the shortest; it follows the unary
operators and `docs/types.md`; the semi-structured prototype does it.
**Against:** the target does not show how many lists the cast passes
through, and `::?` gives null per element, never for the whole list.

**For the whole value's type:** the target states the whole result type,
as in SQL; `::?` can reject a whole list. **Against:** longer on lists; it
reverses the `docs/types.md` sentence above and the semi-structured notes'
decided "A cast applies to each element of its operand", so
`events::struct{id: int}` there would become
`events::list(struct{id: int})`.

**For each immediate element's type:** it matches how `.` and aggregates act
on immediate elements. **Against:** the target is an element type on `zs`
but a list type on `xss`, and no language in common use does this.

The owner leans towards the element type, pointwise.

### How a list type is written in a cast target (Open)

`list(float?)?`, the spelling of `docs/types.md` and the semi-structured
prototype, or `float?[]?`, or both.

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
  (`docs/query-language.md`) would add a third reading.
- Both: Postgres habits work, but a query and its plan text may spell one
  type two ways.

**Recommended: `list(T)` only.** If a cast is pointwise, a list target is
needed only where the value is not a list yet, mainly a dynamic value
(`d::list(int)`), so the longer form is rarely written.

### Several signatures that apply (Recommended)

This cannot happen with today's types. With a later `decimal`, and both
`int -> float` and `int -> decimal` implicit, a call could match two
signatures. **Recommended:** an annotation error. Results then do not
depend on the order of declarations, which the packages notes rule out
("never by import order"), and the rule can be relaxed later without
changing a query that works.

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
   until item 5; it does not wait for the open question on lists), the
   conversion `int -> float`, choosing a signature, one
   implementation per signature, `??` through an implicit cast without
   `to_float`, the display, and `docs/types.md` and `docs/lqp.md`. It needs
   the owner's answer on several signatures that apply. It
   reports the changes under decision 1 with `querydiff` on the corpus and
   generated queries, and asks the owner to confirm the plan graph and
   playground rendering.
5. **Explicit casts between primitives.** `x::T` and `x::?T`, decisions 3 to
   5, the answer to how a cast applies to a list (and, unless it is
   pointwise, how a list type is written), the plan text of `::?` for the
   owner to confirm, `docs/query-language.md`,
   and the language tour, the Language page's planned features and the
   landing roadmap on the site. `querydiff compare origin/main` on the
   corpus and generated queries shows no existing query changing, and its
   generator gains casts on optional and list operands. Its examples on
   optional values need #135. If casts on lists are pointwise, no cast
   between primitives needs a list target, so the spelling of list types
   can wait for the semi-structured work.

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
  notes' deferred `count(doc)` meaning `count(doc::list(dynamic))`. It would
  need an exception to rule 1 of "Choosing a signature".
- **New types** such as `date` or `decimal`.
- **Ints beyond the range of a float**, an edge case left for later.
