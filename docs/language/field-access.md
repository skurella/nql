---
type: language
title: "Field access"
summary: "`x.f` reads field `f` of a struct, or of each element of a list of structs; `a.b.c` is a path of such steps."
status: implemented
---

# Field access

`x.f` reads field `f` of `x`. The element of `x` must be a struct
declaring `f`; otherwise it is an annotation error. On a list of
structs it reads the field of each element, so `students.name` is a
list of names. The result has the list levels of `x` followed by those
of `f`: for `x: list(struct{f: list(int)})`, `x.f` is
`list(list(int))`.

Nested struct fields are navigated with `.` path syntax:

```
address.city
address.country.code     -- arbitrary depth
```

`nested_field.{ }` and `a.b` are complementary: use `.{ }` when projecting multiple sub-fields; use path syntax when referencing a single field in an expression or filter:

```
customer->{ address.{ street, city } }           -- project two sub-fields
customer[address.city = "NYC"]->{ name }        -- path in filter condition
customer->{ city: address.city }                -- path in computed field
customer->{ coords: address.location.coords }   -- arbitrary depth
customer->address->city                          -- each customer's city
```

A bare field name `f` in a step is `it.f` ([steps](steps.md)).

## On an optional struct

If a step in the path is optional (`struct?`), the step gives null when the value is null, and the result type becomes optional:

```
-- address: struct(city: text)?
address.city             -- text?  (null if address is null)
```

[Optional values](optional-values.md#steps-on-an-optional-value) has
the rules.
