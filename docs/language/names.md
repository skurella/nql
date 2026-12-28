---
type: language
title: "Names"
summary: "A bare name resolves nearest first, then the catalog, then the type names, and denotes the whole value it resolves to."
status: implemented
---

# Names

A bare name refers to a value introduced by the query around it or
by the catalog. A bare table name reads the whole table:

```
customer          -- bare name: scan, returns table
```

## Resolution

A name resolves nearest first. Inside a struct projection `x.{…}` that is: a
field written earlier in the struct; then the bound name (`it`, or a
[binder's](it-and-binders.md) name); then a field of the current
element; then whatever the name means where the projection is written,
outward through each enclosing construct; then the catalog; and the
names of the primitive types ([types as values](primitives.md#types-as-values))
last. The first that has the name wins, so a name written in the query
shadows a catalog table of the same name, and either hides a type of
that name. A name found nowhere is an annotation error.

In the example below, each race has a nested table field named
`results`:

```
race->{
    all_time_best: max(results->time),
    results: results->{
        *,
        slower_than_best: time - all_time_best  -- resolves to the field written above
    }
}
```

Only these constructs introduce names: a [struct](structs.md) (its
earlier fields), a [struct projection](struct-projection.md), a
[projection](projection.md), a [filter](filter.md) and a
function's struct argument (the fields of the element, and the bound
name), and a [pipe](pipe.md) (the bound name only). An
[aggregate](aggregates.md), `flatten`, an operator and a list literal
introduce none: their operands resolve where they are written.
[Steps](steps.md) says which names a step of a path sees.

## What a name denotes

A name denotes the whole value it resolves to, as it is for the
current row of the construct that introduced it:

- A catalog name is introduced outside every row: it is the whole
  table in every row. `courses->{n: count(courses)}` gives 3 for each of
  three courses.
- `it`, a binder's name and the fields of an element are introduced
  by the step or function's struct argument applied to that element, one
  row per element. Read from a nested step, they are the enclosing
  element's: in `students->{name, x: results->{n: name}}`, `n` is the
  current student's name.
- A pipe's `it` is introduced for the rows the pipe is evaluated for.
- A field written earlier in a struct is introduced for the rows the
  struct is evaluated for.

Where the name is read, the [enclosing context](enclosing-context.md)
`K` is those rows or rows nested in them. Within one such row the name
is broadcast: the same value in every row of `K` nested in it. So
every expression has one value per row of `K`, which may be a list.

## A table inside a row

A table named inside a projection over itself is the whole table:
`customer->{all: customer}` gives every customer the list of all
customers. A self-join needs nothing more:
`customer->{a: age, same_age: customer[age = a]}` gives, for each
customer, the customers with the same age
([nesting versus joins](nesting-versus-joins.md) compares this with SQL).

A filter can compare fields of two tables the same way:

```nql
left_table->{joined: right_table[l_id = r_id]}
```

For each row of `left_table`, `joined` holds the rows of `right_table`
with a matching id: an equijoin, nested under the left row.
