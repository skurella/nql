The explicit-casts plan has passed two Fable review rounds. It raises six questions. Here are the three about language semantics; the text forms of conversions (a property of the default type catalog), the plan text of `::?` and the error-message wordings come after these.
## Sample data (context)

Every example runs on this catalog, the casts catalog of
`python/tests/catalogs.py` (the design doc's sample data):

```
rows : list(struct{name: text, mark: int, weight: float, bonus: int?, code: text})
rows = [ {name: "Ann", mark: 7, weight: 0.5, bonus: 2,    code: "12"},
         {name: "Bob", mark: 8, weight: 1.5, bonus: null, code: "x"} ]

zs  : list(int?)?        zs  = [1, null]
zn  : list(int?)?        zn  = null
ys  : list(int)?         ys  = [1, 2]
xss : list(list(int))    xss = [[1, 2], [3]]
```

Values the examples read from it:

- `rows.code` is `["12", "x"]`, of type `list(text)`;
- `rows.bonus` is `[2, null]`, of type `list(int?)`;
- `rows.mark` is `[7, 8]`, of type `list(int)`;
- `rows.(1 // (mark - 7))` is Ann's `1 // 0`, a division by zero, and Bob's
  `1 // 1`, which is `1`. Its type is `list(int)`. On its own the query raises
  `division by zero`, and `count(rows.(1 // (mark - 7)))` is `2`, since
  `count` does not read its elements (run on the branch).

No query with `::` can be run yet. The results follow the rules as each column
states them.

## Context: `??` right after a type

The lexer reads the longest token it can, so `??` written right after a type is
the coalesce operator, not a type's `?` followed by another `?`. The same rule
makes `x!=0` read as `x != 0` today.

| Query | Result |
| --- | --- |
| `rows.(bonus::float?? 0.0)` | annotation error `'float' is not optional, but the value may be null there`: it reads `rows.((bonus::float) ?? 0.0)` |
| `rows.(bonus::float? ?? 0.0)` | `[2.0, 0.0]` |
| `rows.(bonus::?float ?? 0.0)` | `[2.0, 0.0]` |

## Q1. A cast of a list: does a failure replace the whole list, or only the failing element? (language)

**What the design doc says** (context). Its Cast node section:

> It converts each element of the operand through the conversion the type
> catalog declares … On a list, `::?` gives null for the whole list, not per
> element, so roadmap item 5 adds to the node the level at which `::?` gives
> null.

and

> A value that does not convert, under `cast_if` false, gives an error value …
> `rows[false].(code::int)` is `[]`.

Decision 7's table:

> `rows.code::?list(int)` | null: `"x"` does not convert, so the whole list
> fails

So `::?` gives null for the whole list. For `::` on a list, the doc says "an
error value", and does not say whether that error value replaces the whole list
or only the element that failed. It also does not say what a cast does with an
error value already inside its operand, such as Ann's division by zero in
`rows.(1 // (mark - 7))`.

The answers differ only where the query's result does not need every element.
An error is raised only if the result needs it (#144): `count` does not read
its elements, and a filter can drop them.

**The alternatives.** For each row of the enclosing context, `v` is the value
the cast converts: the whole list when the target is a list type.

```
A failure replaces the whole value (recommended):
    if v holds an error value:            the result is that error value
    elif an element of v does not convert:
        with ::   the result is an error value ("cannot cast ... to ...")
        with ::?  the result is null
    else:                                  the result is v, converted

A failure replaces only the failing element:
    with ::   each element: converted, or an error value where it fails;
              an error value already in v stays where it is
    with ::?  if an element of v does not convert: the result is null
              else each element converted; an error value already in v stays
```

**Examples:**

| Query | A failure replaces the whole value (recommended) | A failure replaces only the failing element |
| --- | --- | --- |
| `rows.code::list(int)` | raises `cannot cast "x" to int` | raises `cannot cast "x" to int` |
| `count(rows.code::list(int))` | raises `cannot cast "x" to int` | `2` |
| `(rows.code::list(int))[false]` | raises `cannot cast "x" to int` | `[]` |
| `rows.(code::int)` | raises `cannot cast "x" to int` | raises `cannot cast "x" to int` |
| `count(rows.(code::int))` | `2`: each code is cast on its own row, so each failure replaces one element | `2` |
| `rows.code::?list(int)` | `null` | `null` |
| `count((rows.code::?list(int))!)` | raises `'!' found null` | raises `'!' found null` |
| `count(rows.(1 // (mark - 7)))` (no cast) | `2` | `2` |
| `count(rows.(1 // (mark - 7))::list(float))` | raises `division by zero` | `2` |
| `count((rows.(1 // (mark - 7))::?list(float))!)` | raises `division by zero` | `2` |

**Recommendation: a failure replaces the whole value.**

- Gained: one rule. Where both `e::T` and `e::?T` pass the annotation
  checks: at a row whose value holds no error value, `e::T` is an error value
  exactly where `e::?T` is null; everywhere else the two results are equal. So
  `count(rows.code::list(int))` behaves as `count((rows.code::?list(int))!)`.
  The cast states the shape of the whole value, as decision 7 says.
- Lost: a query that never reads the failing element still fails. To keep the
  other elements, convert element by element: `rows.(code::int)`. A cast of a
  list that holds an error value fails as a whole, even under `::?`, while
  `count` of the same list without a cast counts it.
- It gives the node's new `depth` field a meaning the design doc does not:
  besides where `::?` gives null, `depth` is where `::` puts its error value.
  The doc's Cast node section would be updated to say so.

**Other languages.**

- Postgres and DuckDB: `CAST(ARRAY['12', 'x'] AS INT[])` fails the statement.
  They have no errors that are raised only when needed, so they cannot show the
  difference.
- Spark: `try_cast` of an array gives null for the whole array, as `::?` does.

## Q2. Under `::?`, a null below the level `::?` makes optional (language)

**What the design doc says** (context). Decision 4:

> `x::?T` gives null where a value does not convert, and for a null value.

Decision 5:

> A cast to a type that is not optional needs a value that is not optional;
> write `!` first. `x::T?` and `x::?T` accept an optional value.

`::?` makes the target optional at the top level: the whole value is `T?`. For
a list target, the value may also have a null inside it, where the target
written after `::?` is not optional. The doc does not say whether that is an
annotation error, by decision 5 applied at that level, or a value that "does
not convert", so that the whole value becomes null.

**The alternatives:**

```
::? makes only the top level optional; every other level follows decision 5 (recommended):
    for each level below the top, list or element:
        may be null in the value and not optional in the target  -> annotation error

::? gives null for the whole value wherever a null meets a level the target does not make optional:
    no annotation error for such a level;
    at run time, a null there makes the whole value null
```

**Examples.** The data: `rows.bonus` is `[2, null]` (`list(int?)`), `zs` is
`[1, null]` (`list(int?)?`), and `zn` is `null` (`list(int?)?`).

| Query | `::?` makes only the top level optional (recommended) | `::?` gives null for the whole value |
| --- | --- | --- |
| `rows.(bonus::?float)` | `[2.0, null]`, of type `list(float?)` | `[2.0, null]`, of type `list(float?)` |
| `rows.bonus::?list(float)` | annotation error `'float' is not optional, but the value may be null there` | `null`, of type `list(float)?` |
| `rows.bonus::?list(float?)` | `[2.0, null]`, of type `list(float?)?` | `[2.0, null]`, of type `list(float?)?` |
| `zs::?list(float)` | annotation error `'float' is not optional, but the value may be null there` | `null`, of type `list(float)?` |
| `zs::?list(float?)` | `[1.0, null]`, of type `list(float?)?` | `[1.0, null]`, of type `list(float?)?` |
| `zn::?list(float)` | annotation error `'float' is not optional, but the value may be null there` | `null`, of type `list(float)?` |
| `zn::?list(float?)` | `null`, of type `list(float?)?` | `null`, of type `list(float?)?` |

**Recommendation: `::?` makes only the top level optional.**

- Gained: decision 5 is one rule at every level, for `::` and `::?` alike. The
  only thing `::?` adds is the `?` of the top level and null for a conversion
  that fails.
- Lost: no single cast says "this list, only if it has no null". With the
  other alternative, `rows.bonus::?list(float)` says exactly that.

**Other languages.** None in common use has an equivalent to compare with.

- SQL array casts (Postgres, DuckDB, Spark's `try_cast`) cannot write an
  array whose elements may not be null, so a null element is always admitted.
- Kotlin's `as? List<Int>` checks only that the value is a list: type
  arguments are erased, and the elements are never inspected.
- TypeScript's `as` is checked only at compile time.

## Q3. May a list target add `?` where the value has none? A change to decision 7's wording (language)

**What the design doc says** (context). Decision 7:

> on a list, the target is a list type with the same list levels, each `?`
> included.

Its Cast node section:

> the builder checks that its list levels and their `?` match the operand's

Read as written, a list target's `?` must match the value's exactly, the
element's included. A target without list levels may add `?`:
`docs/query-language.md` makes `created::date?` valid for a value that is not
optional, which on the sample data is `rows.(mark::float?)`. So the element may
gain a `?` in `mark::float?` but not in `rows.mark::list(float?)`.

**Proposed change.** Decision 7: "on a list, the target is a list type with the
same list levels; each level that may be null in the value, list or element, is
optional in the target, and the target may make any level optional." Cast node
section: "the builder checks that its list levels match the operand's, and that
each `?` of the operand's is in the target".

**The alternatives:**

```
As written now:
    the list levels match in number;
    with list levels: each ? of the target, lists and element, equals the value's
                      (the top level's ? may come from ::?)
    without list levels: the value's ? => the target's ?; the target may add one

Proposed:
    the list levels match in number;
    at every level, list or element: the value's ? => the target's ?;
    the target may make any level optional
```

**Examples.** The data: `ys` is `[1, 2]` (`list(int)?`), `xss` is
`[[1, 2], [3]]` (`list(list(int))`), `rows.mark` is `[7, 8]` (`list(int)`),
`zs` is `[1, null]` (`list(int?)?`), and `rows.bonus` is `[2, null]`
(`list(int?)`).

| Query | As written now | Proposed (recommended) |
| --- | --- | --- |
| `ys::list(float)?` | `[1.0, 2.0]`, of type `list(float)?` | `[1.0, 2.0]`, of type `list(float)?` |
| `ys::list(float?)?` | annotation error `'float?' is optional, but the value is never null there` | `[1.0, 2.0]`, of type `list(float?)?` |
| `ys::list(float)` | annotation error `'list(float)' is not optional, but the value may be null there` | annotation error `'list(float)' is not optional, but the value may be null there` |
| `rows.mark::list(int)?` | annotation error `'list(int)?' is optional, but the value is never null there` | `[7, 8]`, of type `list(int)?` |
| `xss::list(list(float)?)` | annotation error `'list(float)?' is optional, but the value is never null there` | `[[1.0, 2.0], [3.0]]`, of type `list(list(float)?)` |
| `rows.(mark::float?)` | `[7.0, 8.0]`, of type `list(float?)` | `[7.0, 8.0]`, of type `list(float?)` |
| `zs::?list(float?)` | `[1.0, null]`, of type `list(float?)?` | `[1.0, null]`, of type `list(float?)?` |
| `rows.mark::?list(float?)` | annotation error `'float?' is optional, but the value is never null there` | `[7.0, 8.0]`, of type `list(float?)?` |
| `rows.bonus::?list(float)` | with Q2's recommendation: annotation error `'float' is not optional, but the value may be null there`; with Q2's other alternative: `null` | with Q2's recommendation: annotation error `'float' is not optional, but the value may be null there`; with Q2's other alternative: `null` |

**Recommendation: the proposed wording.**

- Gained: a list level and its element follow one rule, and a cast with list
  levels follows the same rule as one without. There is no corner case.
- Lost: a target can make a list optional that is never null. That is harmless:
  the value's type only widens, as `mark::float?` widens an element today.

**Other languages.**

- Kotlin lets a `List<Int>` be used as a `List<Int?>`, and a
  `List<List<Int>>` as a `List<List<Int>?>`: a read-only list widens at any
  level. TypeScript does the same for `number[]` to `(number | null)[]`, at any
  level.
- SQL array casts have no non-null level: an array and its elements may always
  be null, so the question does not arise there.

