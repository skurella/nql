---
title: Functions and operators
summary: Every function and operator, by group, each with an example.
order: 19
section: The language
---

# Functions and operators

`nq functions` lists them, and `nq functions NAME` shows how to call one.

```console
$ nq functions round
round: The number rounded to `digits` after the point (none by default), halves away from zero.

  round(number: int)
  round(number: float)
  round(number: int, digits: int)
  round(number: float, digits: int)

  $ nq 'round(2.675, 2)'
  2.68
```

Unless a section says otherwise, a function takes single values and applies to each element
of a list. On a missing value it gives null. In a signature below, `[…]` marks what
can be left out.

## Aggregates

Each makes one value of a list, see [Aggregates and group](aggregates.md). All but `count`
skip null elements.

| Function | Gives | Of an empty list |
| --- | --- | --- |
| `count(x)` | the number of elements | 0 |
| `sum(x)` | the total of the numbers | 0 |
| `avg(x)` | the mean: a float, or a decimal for decimals | null |
| `min(x)`, `max(x)` | the smallest, the largest | null |
| `any(x)`, `all(x)` | whether one, or all, of the bools are true | `false`, `true` |
| `single(x)` | the one element | an error |

```console
$ nq 'count([10, 20, 30])'
3
$ nq 'sum([1, 2, 3])'
6
$ nq 'avg([1, 2, 6])'
3.0
$ nq 'min([3, 1, 2])'
1
$ nq 'max(["pear", "apple"])'
"pear"
$ nq 'any([1, 2].(it > 1))'
true
$ nq 'all([1, 2].(it > 1))'
false
$ nq 'single([7])'
7
```

## Lists

| Function | Gives |
| --- | --- |
| `flatten(x)` | the list levels of `x` joined into one |
| `group(x, [by: {…}], [into: {…}])` | one row per key, see [group](aggregates.md#group) |
| `sort(x, [by: key])` | the elements in order, stable, null last |
| `desc(x)`, `asc(x)` | a key, or a list, marked to sort that way |
| `distinct(x)` | each element once, first seen first |
| `union(a, b)` | the elements of both lists, each once |
| `union_all(a, b)` | the elements of `a`, then those of `b` |
| `recurse(start, step, [distinct: {…}], [max_depth: n])` | what `step` reaches, see [Recursion](recursion.md) |

`distinct` and `group` count the numbers 1 and 1.0 as one value.

```console
$ nq 'flatten([[1, 2], [3]])'
[1, 2, 3]
$ nq 'group([{c: "a", n: 1}, {c: "b", n: 2}, {c: "a", n: 3}], by: {c}, into: {total: sum(n)})'
[{"c": "a", "total": 4}, {"c": "b", "total": 2}]
$ nq 'sort([{n: 2}, {n: 1}], by: n)'
[{"n": 1}, {"n": 2}]
$ nq 'sort(desc([3, 1, 2]))'
[3, 2, 1]
$ nq 'sort([3, 1, 2], by: desc(it))'
[3, 2, 1]
$ nq 'distinct([2, 1, 2])'
[2, 1]
$ nq 'union([1, 2], [2, 3])'
[1, 2, 3]
$ nq 'union_all([1, 2], [2, 3])'
[1, 2, 2, 3]
$ nq 'recurse(1, n => [n * 2], max_depth: 3)'
[1, 2, 4, 8]
```

## Optional values

See [Optional values and errors](optional.md). `has_value` tests the outermost `?`, and on
a list that is not optional, its elements.

```console
$ nq 'customers.{name, has: has_value(phone)}' shop.db -t table
name           has
─────────────  ─────
Ada Byron      true
Bruno Keller   false
Chiara Rossi   true
Dmitri Volkov  false
Élise Martin   true
Farid Haddad   false
```

## Text

| Function | Gives |
| --- | --- |
| `length(s)` | the number of characters |
| `lower(s)`, `upper(s)` | the text in that case |
| `trim(s)` | without white space at either end |
| `contains(s, part)`, `starts_with(s, part)`, `ends_with(s, part)` | a bool, case matters |
| `replace(s, from, to)` | each `from` replaced |
| `split(s, sep)` | the list of parts |
| `join(list, sep)` | the texts joined, null elements left out |
| `slice(s, from, [to])` | characters, negative counts from the end |
| `concat(a, b, …)` | the texts one after another, up to 16 |
| `matches(s, regex)` | whether the regex matches anywhere |
| `extract(s, regex)` | the first group or the match, or null |

```console
$ nq 'length("Ada")'
3
$ nq 'lower("Ada")'
"ada"
$ nq 'upper("Ada")'
"ADA"
$ nq 'trim("  Ada ")'
"Ada"
$ nq '[contains("Lovelace", "love"), contains("Lovelace", "Love")]'
[false, true]
$ nq 'starts_with("Lovelace", "Love")'
true
$ nq 'ends_with("Lovelace", "lace")'
true
$ nq 'replace("a-b-c", "-", " ")'
"a b c"
$ nq 'split("a,b,c", ",")'
["a", "b", "c"]
$ nq 'join(["a", "b"], ", ")'
"a, b"
$ nq 'slice("Lovelace", -4)'
"lace"
$ nq 'concat("Ada", " ", "Lovelace")'
"Ada Lovelace"
$ nq 'matches("CS101", "^[A-Z]+[0-9]+$")'
true
$ nq 'extract("CS101", "[0-9]+")'
"101"
```

`+` does not join texts. Use `concat`.

## Numbers

| Function | Gives |
| --- | --- |
| `abs(n)` | without the sign |
| `round(n, [digits])` | halves away from zero |
| `floor(n)`, `ceil(n)` | the whole number below, above |

```console
$ nq 'abs(-3)'
3
$ nq 'round(2.675, 2)'
2.68
$ nq 'floor(2.5)'
2.0
$ nq 'ceil(2.5)'
3.0
```

`floor` and `ceil` of a float give a float.

## Dates and times

These take a date or a timestamp. Text needs a cast, CSV dates included.

| Function | Gives |
| --- | --- |
| `date(t)` | the day |
| `year(t)`, `quarter(t)`, `month(t)`, `day(t)` | that part |
| `weekday(t)` | 1 for Monday to 7 |
| `hour(t)`, `minute(t)`, `second(t)` | that part |
| `truncate(t, unit)` | the start of the `"year"`, `"quarter"`, `"month"`, `"week"`, `"day"`, `"hour"`, `"minute"` or `"second"` |
| `add_days(t, n)`, `add_seconds(t, n)` | a later time |
| `seconds_between(a, b)` | whole seconds from `a` to `b`: how to subtract two times |
| `epoch(t)` | seconds since 1970 |

```console
$ nq 'date("2026-03-05 14:30:00"::timestamp)'
"2026-03-05"
$ nq '"2026-03-05 14:30:00"::timestamp | {y: year(it), q: quarter(it), m: month(it), d: day(it), wd: weekday(it)}'
{"y": 2026, "q": 1, "m": 3, "d": 5, "wd": 4}
$ nq '"2026-03-05 14:30:45"::timestamp | {h: hour(it), m: minute(it), s: second(it)}'
{"h": 14, "m": 30, "s": 45}
$ nq 'truncate("2026-03-05 14:30:00"::timestamp, "month")'
"2026-03-01T00:00:00Z"
$ nq 'add_days("2026-03-05 14:30:00"::timestamp, 7)'
"2026-03-12T14:30:00Z"
$ nq 'add_seconds("2026-03-05 14:30:00"::timestamp, 3600)'
"2026-03-05T15:30:00Z"
$ nq 'seconds_between("2026-03-05 14:30:00"::timestamp, "2026-03-06 09:00:00"::timestamp)'
66600
$ nq 'epoch("2026-03-05 14:30:00"::timestamp)'
1772721000
```

There is no `now()`. A query reads only its sources; pass the time with `--arg`.

```console
$ nq --arg since=2026-09-20 'commits[author.time > since::timestamp].short' project
["5172300", "1a621f4", "240f9c2"]
```

## Dynamic values and types

See [Data without a schema](dynamic.md).

| Function | Gives |
| --- | --- |
| `kind(d)` | `"object"`, `"list"`, `"text"`, `"int"`, `"float"`, `"decimal"`, `"bool"`, `"date"` |
| `entries(d)` | the keys and values of an object |
| `list(T)` | the type of a list of `T` |

```console
$ nq 'kind("x"::dynamic)'
"text"
$ nq 'entries({a: 1, b: 2}::dynamic)'
[{"key": "a", "value": 1}, {"key": "b", "value": 2}]
$ nq '[1, 2]::list(float)'
[1.0, 2.0]
```

## Operators

Tightest first. Operators apply to each element of a list, and at most one side may be a
list.

| Operators | Meaning |
| --- | --- |
| `.f`, `.{…}`, `.(…)`, `[…]`, `f(…)`, `x!`, `T?`, `x::T`, `x::?T` | steps, calls, assert, optional type, cast |
| `-x` | negation |
| `*`, `/`, `//`, `%` | multiply, divide, divide down, remainder |
| `+`, `-` | add, subtract |
| `??` | use the right side where the left is null |
| `=`, `!=`, `<`, `<=`, `>`, `>=` | compare, one pair only: `a < b and b < c` |
| `not`, `and`, `or` | logic, with null as in SQL |
| `\|` | pipe |

```console
$ nq '{a: -(2 + 3) * 2, b: 7 // 2, c: 7 % 2}'
{"a": -10, "b": 3, "c": 1}
$ nq '1 < 2 and 2 < 3'
true
$ nq '"a" < "b"'
true
$ nq 'not (1 = 2) or false'
true
$ nq '[1, 2] + 1'
[2, 3]
```

Numbers compare with numbers, and texts, dates, timestamps, bools and enums each with their
own kind. A date and a timestamp need a cast, and structs and lists do not compare. There is
no `in`: in a filter write `any(["NL", "DE"] = country)`. There is no `if` or `case` yet,
see [From SQL and jq](coming-from.md).
