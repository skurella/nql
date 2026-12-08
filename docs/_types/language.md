---
kind: mdbase.type
name: language
version: 1

match:
  path_glob: "language/**/*.md"

schema:
  dialect: json-schema-2020-12
  value:
    $schema: "https://json-schema.org/draft/2020-12/schema"
    type: object
    required: [type, title, summary, status]
    additionalProperties: false
    properties:
      type:
        const: language
      title:
        type: string
        minLength: 1
      summary:
        type: string
        minLength: 1
      status:
        enum: [implemented, partial, planned]

collection:
  display:
    name_field: title
    description_field: summary
---

# Language spec

A user-facing spec: what a query means, for someone who writes queries.

A language page speaks of rows, list levels, the
[enclosing context](../language/enclosing-context.md) `K`, immediate
elements, steps and paths, bound names and binders, lifting, pointwise
and broadcast. It names no frame, alignment, axis, cardinality or LQP
node, and writes no type as `T @ (A,)`: those belong to the
[implementation specs](implementation.md).

`status` says how much of the page `main` implements:

- `implemented`: everything on the page.
- `partial`: everything except what the page lists under "Not implemented
  yet".
- `planned`: nothing yet.
