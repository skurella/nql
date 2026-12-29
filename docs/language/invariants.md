---
type: language
title: "Language invariants"
summary: "The rules that hold across the whole language, one line each, with the page that explains it."
status: partial
---

# Language invariants

Every page of the language spec follows these rules; the
[syntax summary](syntax-summary.md) lists the constructs. The plan and
the executor have [their own](../implementation/invariants.md).

1. **Values nest, and only a `->` step and `flatten` join lists.** A `->`
   step, an aggregate and `group` act on the immediate elements of their
   input. A `->` step joins the lists it gives, one level, and `flatten`
   every level; nothing else changes a list of lists. A scalar operator is
   pointwise through every list level and changes none.
   [Data model](data-model.md),
   [immediate elements](enclosing-context.md#immediate-elements),
   [steps](steps.md#--puts-the-results-into-one-list),
   [flatten](flatten.md)
2. **Rules are stated per row.** An expression is evaluated once per
   row of its enclosing context `K`, and means the same in every
   context, except where a step shadows a name it uses.
   [The enclosing context](enclosing-context.md)
3. **A name denotes the whole value it resolves to**, as it is for the
   current row of the construct that introduced it; in rows nested
   more deeply it is broadcast.
   [Names](names.md#what-a-name-denotes)
4. **Names resolve nearest first, then the catalog, then the type
   names.** Only a struct, a step's body, a filter predicate, a
   function's struct argument and a pipe introduce names; aggregates, `flatten`, operators and list
   literals introduce none. [Names](names.md#resolution)
5. **A step does not see earlier steps' elements.** In a path `x.s.t`,
   a step sees the fields of the element it is applied to and every
   name visible where the path is written, but not the fields of the
   elements of earlier steps. [Steps](steps.md)
6. **A field sees the fields before it.** Of its own struct's fields,
   a field sees only those written before it.
   [Structs](structs.md#a-field-sees-the-fields-before-it)
7. **One list operand at most.** A binary operator between two
   operands that are both lists in each row is an annotation error,
   never a Cartesian product. A list named inside a row is the whole
   list, nested in that row.
   [Operators](operators.md#at-most-one-list-operand),
   [names](names.md#a-table-inside-a-row)
8. **One value and a list holding one value are different types.**
   Types are static: how many elements a list holds is data and never
   enters a type. There is no implicit conversion from a list to one
   of its elements. [Lists](lists.md)
9. **No type is optional by default**, and a type always says whether
   null can appear. Steps, operators and functions carry null; `and`,
   `or`, `??`, `has_value`, `!` and the pipe are the exceptions.
   [Optional values](optional-values.md)
10. **A query that parses can fail in two ways.** An annotation
    error is found before the query runs, whatever the data. An
    execution error is raised only
    if the query's result needs the failed value; the plan may compute
    anything early, as long as an error from elsewhere does not
    propagate. Which error is raised when several reach the result is
    the implementation's choice.
    [Error propagation](error-propagation.md)

## Not implemented yet

- Invariant 9: not every construct carries null yet;
  [optional values](optional-values.md#not-implemented-yet) lists what
  is missing.
