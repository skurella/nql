# Explicit casts: questions for the owner

Explicit casts let a query convert a value between primitives: `mark::float`,
`code::?int`. They are roadmap item 5 of `docs/2026-12-05 type catalog and
casts.md`, built on branch `explicit-casts`, stacked on `implicit-casts`.

Decisions 1-11 of the design doc are settled. Implementing them raises six
questions:

- Q1-Q3 are **language** semantics;
- Q4 is a property of the **default type catalog** (the text forms that
  decision 3 left open);
- Q5 is **display**;
- Q6 asks you to confirm error-message wordings, an **implementation** choice.

Each question gives a recommendation. Anything else here is marked
**context**.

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

## Q4. The exact text forms (default type catalog)

This is the design doc's open question, "Exact text forms", answered in this
item.

**Context, settled by decision 3**: text converts to `int` and `float` only
with ASCII digits, and spaces around it are ignored. `"-3"::int` is `-3`.
`float -> text` and `text -> float` fail on infinity and NaN. Which characters
count as spaces is part (h).

Eight parts. Answer each with the recommended column, or another.

### (a) `text -> int`

```
An NQL int literal, with an optional + or - (recommended):
    match  spaces* [+-]? [0-9]+ spaces*

Only text that int -> text writes:
    match  spaces* (0 | -?[1-9][0-9]*) spaces*
```

| Query | An NQL int literal, with an optional `+` or `-` (recommended) | Only text that `int -> text` writes |
| --- | --- | --- |
| `"-3"::int` | `-3` | `-3` |
| `"+5"::int` | `5` | fails: `cannot cast "+5" to int` |
| `"007"::int` | `7`, as the NQL literal `007` is `7` | fails: `cannot cast "007" to int` |
| `"0"::int` | `0` | `0` |
| `"-0"::int` | `0` | fails: `cannot cast "-0" to int` |
| `"1_000"::int` | fails: `cannot cast "1_000" to int` | fails: `cannot cast "1_000" to int` |
| `"1e3"::int` | fails: `cannot cast "1e3" to int` | fails: `cannot cast "1e3" to int` |
| `"1.0"::int` | fails: `cannot cast "1.0" to int` (`"1.0"::float::int` is `1`) | fails: `cannot cast "1.0" to int` |
| `rows.(code::?int)` | `[12, null]` | `[12, null]` |

### (b) `text -> float`

```
An NQL int or float literal, with an optional + or - (recommended):
    match  spaces* [+-]? (digits ["." digits?] | "." digits) ([eE] [+-]? digits)? spaces*

Only text that int -> text or float -> text writes:
    the text equals int -> text or float -> text (part f) of the number it reads
```

| Query | An NQL int or float literal, with an optional `+` or `-` (recommended) | Only text that `int -> text` or `float -> text` writes |
| --- | --- | --- |
| `"2.5"::float` | `2.5` | `2.5` |
| `"3"::float` | `3.0` | `3.0` |
| `"2.50"::float` | `2.5` | fails: `cannot cast "2.50" to float` |
| `"1e3"::float` | `1000.0` | fails: `cannot cast "1e3" to float` (`float -> text` writes `"1000.0"`) |
| `"1E3"::float` | `1000.0` | fails: `cannot cast "1E3" to float` |
| `"1e+3"::float` | `1000.0` | fails: `cannot cast "1e+3" to float` |
| `"1e16"::float` | `1e16` | `1e16` with part (f)'s recommendation; fails with part (f)'s other alternative, which writes `"1e+16"` |
| `".5"::float` | `0.5` | fails: `cannot cast ".5" to float` |
| `"5."::float` | `5.0` | fails: `cannot cast "5." to float` |
| `"+1.5"::float` | `1.5` | fails: `cannot cast "+1.5" to float` |
| `"-1.5e-3"::float` | `-0.0015` | fails: `cannot cast "-1.5e-3" to float` (`float -> text` writes `"-0.0015"`) |
| `"inf"::float` | fails: `cannot cast "inf" to float` | fails: `cannot cast "inf" to float` |
| `"1e400"::float` | fails: `cannot cast "1e400" to float` (beyond a float) | fails: `cannot cast "1e400" to float` |

### (c) `text -> bool`: letter case

```
Lowercase only (recommended):  "true" -> true, "false" -> false, anything else fails
Any letter case:               lowercase the text first, then as above
```

| Query | Lowercase only (recommended) | Any letter case |
| --- | --- | --- |
| `"true"::bool` | `true` | `true` |
| `"false"::bool` | `false` | `false` |
| `"True"::bool` | fails: `cannot cast "True" to bool` | `true` |
| `"TRUE"::bool` | fails: `cannot cast "TRUE" to bool` | `true` |
| `"yes"::bool` | fails: `cannot cast "yes" to bool` | fails: `cannot cast "yes" to bool` |
| `"1"::bool` | fails: `cannot cast "1" to bool` | fails: `cannot cast "1" to bool` |

Lowercase only matches the literals `true` and `false`, and what
`bool -> text` writes. Postgres also accepts `t`, `yes` and `1`, in any case.

### (d) `text -> timestamp`: which texts

```
ISO 8601 extended format: a date, or a date, T and a time with seconds, the offset optional (recommended):
    YYYY-MM-DD
    or YYYY-MM-DD T HH:MM:SS [.fraction] [Z | +HH:MM | -HH:MM]
    T and Z may also be lowercase; the date must exist

The same, and a space in place of T:
    the same, and YYYY-MM-DD HH:MM:SS ... as SQL writes timestamps
```

For comparison, RFC 3339's timestamp is the second line with the offset
required, and RFC 3339 has no date-only timestamp; it allows lowercase `t` and
`z`.

The results are written through `::text`, with part (e)'s recommendation (the
text kept as written):

| Query | ISO 8601 extended format: a date, or a date, `T` and a time with seconds, the offset optional (recommended) | The same, and a space in place of `T` |
| --- | --- | --- |
| `"2024-01-15"::timestamp::text` | `"2024-01-15"` | `"2024-01-15"` |
| `"2024-01-15T10:00:00"::timestamp::text` | `"2024-01-15T10:00:00"` | `"2024-01-15T10:00:00"` |
| `"2024-01-15T10:00:00.5Z"::timestamp::text` | `"2024-01-15T10:00:00.5Z"` | `"2024-01-15T10:00:00.5Z"` |
| `"2024-01-15T10:00:00+01:00"::timestamp::text` | `"2024-01-15T10:00:00+01:00"` | `"2024-01-15T10:00:00+01:00"` |
| `"2024-01-15t10:00:00z"::timestamp::text` | `"2024-01-15t10:00:00z"` | `"2024-01-15t10:00:00z"` |
| `"2024-01-15 10:00:00"::timestamp::text` | fails: `cannot cast "2024-01-15 10:00:00" to timestamp` | `"2024-01-15 10:00:00"` |
| `"2024-01-15T10:00"::timestamp` | fails: `cannot cast "2024-01-15T10:00" to timestamp` (no seconds) | fails: `cannot cast "2024-01-15T10:00" to timestamp` |
| `"2024-02-30"::timestamp` | fails: `cannot cast "2024-02-30" to timestamp` | fails: `cannot cast "2024-02-30" to timestamp` |
| `"2024-W03-1"::timestamp` | fails: `cannot cast "2024-W03-1" to timestamp` | fails: `cannot cast "2024-W03-1" to timestamp` |
| `"20240115"::timestamp` | fails: `cannot cast "20240115" to timestamp` | fails: `cannot cast "20240115" to timestamp` |

Python's `datetime.fromisoformat` alone would also accept the last two, and
`"2024-01-15T10:00"`, so the forms are matched explicitly.

### (e) The timestamp a text gives, and `timestamp -> text`

```
Kept as written (recommended):
    the timestamp is the text, without the spaces around it (part g);
    timestamp -> text gives that text

One canonical form:
    YYYY-MM-DDTHH:MM:SS[.fraction], uppercase, fraction without trailing zeros;
    a date alone gets T00:00:00; an offset is converted to Z;
    timestamp -> text gives that form
```

| Query | Kept as written (recommended) | One canonical form |
| --- | --- | --- |
| `"2024-01-15"::timestamp::text` | `"2024-01-15"` | `"2024-01-15T00:00:00"` |
| `"2024-01-15t10:00:00z"::timestamp::text` | `"2024-01-15t10:00:00z"` | `"2024-01-15T10:00:00Z"` |
| `"2024-01-15T10:00:00+01:00"::timestamp::text` | `"2024-01-15T10:00:00+01:00"` | `"2024-01-15T09:00:00Z"` |
| `"2024-01-15T10:00:00.500"::timestamp::text` | `"2024-01-15T10:00:00.500"` | `"2024-01-15T10:00:00.5"` |

In both, `timestamp -> text` gives text that converts back.

- Kept as written: no rule about time zones is needed until timestamps get
  operators (they have none: no comparison, no `date`). But `group` sees
  `"2024-01-15T10:00:00+01:00"` and `"2024-01-15T09:00:00Z"`, the same
  instant, as two keys.
- One canonical form: `group` sees instants. But this item would then have to
  decide how a timestamp without an offset relates to one with an offset.

### (f) `float -> text`

Decision 3: always with a fraction or an exponent. What is open is the spelling
of the exponent.

```
Shortest digits that read back, exponent as NQL literals write it (recommended):
    Python's repr, with "e+" written "e" and the exponent's leading zeros dropped

Python's repr (also JSON's and Postgres's):
    repr(value)
```

| Query | Shortest digits, exponent as NQL literals write it (recommended) | Python's `repr` |
| --- | --- | --- |
| `0.5::text` | `"0.5"` | `"0.5"` |
| `2.0::text` | `"2.0"` | `"2.0"` |
| `(-0.0)::text` | `"-0.0"` | `"-0.0"` |
| `0.0001::text` | `"0.0001"` | `"0.0001"` |
| `123456789.0::text` | `"123456789.0"` | `"123456789.0"` |
| `9007199254740992.0::text` | `"9007199254740992.0"` | `"9007199254740992.0"` |
| `1e16::text` | `"1e16"` | `"1e+16"` |
| `1.5e-7::text` | `"1.5e-7"` | `"1.5e-07"` |

Both read back through `text -> float`. The recommended form is the one the
docs write float literals in (`1e3`).

### (g) Spaces around text for `bool` and `timestamp`

Decision 3 ignores spaces around a number. For `bool` and `timestamp` it does
not say.

```
Ignored, as for numbers (recommended):  strip spaces around, then match
Not ignored:                            match the text as it is
```

| Query | Ignored, as for numbers (recommended) | Not ignored |
| --- | --- | --- |
| `" false "::bool` | `false` | fails: `cannot cast " false " to bool` |
| `" 2024-01-15 "::timestamp::text` | `"2024-01-15"` (part (e)'s recommendation keeps the text without the spaces) | fails: `cannot cast " 2024-01-15 " to timestamp` |

### (h) Which characters are spaces

```
ASCII whitespace (recommended):  space, tab, line feed, carriage return, form feed, vertical tab
What NQL's grammar ignores between tokens (%ignore /\s+/, Python's \s):
                                 the ASCII whitespace, and Unicode whitespace such as a no-break space
```

| Query | ASCII whitespace (recommended) | What NQL's grammar ignores between tokens |
| --- | --- | --- |
| `" 12 "::int` | `12` | `12` |
| `"\u00a012"::int` (a no-break space, then `12`) | fails: `cannot cast "\u00a012" to int` | `12` |

ASCII whitespace matches decision 3, which already limits the digits to ASCII.

## Q5. The plan text of a cast (display)

**Context.** A plan line for `!` prints its depth: `assert_present %0 depth 0`.
An implicit cast prints `cast %2 to float : float @ (A,)` on the branch. A cast
node now records `depth`, the level whose value converts as one, where `::?`
gives null.

```
The target as the query writes it (recommended):
    cast | cast_if  <operand> to <target with the list levels past depth> : <type>
    (the ? that ::? adds at depth is not written, so ::?int and ::?int? print the same)

depth printed on every cast:
    cast | cast_if  <operand> to <one element's type> depth <n> : <type>
```

| Query | The target as the query writes it (recommended) | `depth` printed on every cast |
| --- | --- | --- |
| `rows.(code::?int)` | `%2 = cast_if %1 to int : int? @ (A,)` | `%2 = cast_if %1 to int depth 1 : int? @ (A,)` |
| `rows.(code::?int?)` | `%2 = cast_if %1 to int : int? @ (A,)` | `%2 = cast_if %1 to int depth 1 : int? @ (A,)` |
| `rows.code::?list(int)` | `%2 = cast_if %1 to list(int) : int @ (A?,)` | `%2 = cast_if %1 to int depth 0 : int @ (A?,)` |
| `zs::list(float?)?` | `%1 = cast %0 to list(float?)? : float? @ (A?,)` | `%1 = cast %0 to float? depth 0 : float? @ (A?,)` |
| `zs * 0.5`, an implicit cast (on the branch: `%1 = cast %0 to float? : float? @ (A?,)`) | `%1 = cast %0 to float? : float? @ (A?,)` | `%1 = cast %0 to float? depth 1 : float? @ (A?,)` |

**Recommendation: the target as the query writes it.**

- Gained: the plan reads like the query, as the semi-structured prototype's
  plan text does, and no existing plan changes.
- Lost: the depth is read off the list levels shown, rather than printed.

The playground's plan graph follows the choice: a node labelled
`cast_if list(int)`, or `cast_if int` with the depth beside it. Screenshots of
both will come with the prototype.

## Q6. Error-message wordings (implementation, for confirmation)

The messages state the fact, without hints (AGENTS.md). The design doc's
"write `bonus!::float` or `bonus::float?`" is read as explanation, not as
message text. Confirm the wordings, or say which to change, and whether you
want hints.

| Query | Message |
| --- | --- |
| `rows.(mark::date)` | `unknown type 'date'` |
| `rows.(mark::foo(int))` | `unknown type 'foo'` |
| `rows.(mark::int(float))` | `type 'int' takes no element type` |
| `rows.(mark::list)` | `type 'list' needs an element type` |
| `rows.(mark::struct)` | `casts to a struct are not supported yet` (struct targets come with the semi-structured work) |
| `zs::float?` | `the cast's target has 0 list levels, but the value has 1` |
| `xss::list(float)` | `the cast's target has 1 list level, but the value has 2` |
| `rows::list(int)` | `cannot cast a struct to int` |
| `true::int` | `no conversion from bool to int` |
| `rows.(bonus::float)` | `'float' is not optional, but the value may be null there` |
| `zs::list(float?)` | `'list(float?)' is not optional, but the value may be null there` |
| `rows.code::list(int)` (at run time) | `cannot cast "x" to int` |
| `1.5::int` (at run time) | `cannot cast 1.5 to int` |
