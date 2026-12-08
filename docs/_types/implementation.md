---
kind: mdbase.type
name: implementation
version: 1

match:
  path_glob: "implementation/**/*.md"

schema:
  dialect: json-schema-2020-12
  value:
    $schema: "https://json-schema.org/draft/2020-12/schema"
    type: object
    required: [type, title, summary]
    additionalProperties: false
    properties:
      type:
        const: implementation
      title:
        type: string
        minLength: 1
      summary:
        type: string
        minLength: 1

collection:
  display:
    name_field: title
    description_field: summary
---

# Implementation spec

How the LQP builder, the LQP and the executor realise the
[language](language.md): the decisions that span modules, their invariants,
and the reasons for them. What one class or function does is in its
docstring, not here.
