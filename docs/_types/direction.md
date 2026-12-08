---
kind: mdbase.type
name: direction
version: 1

match:
  path_glob: "directions/**/*.md"

schema:
  dialect: json-schema-2020-12
  value:
    $schema: "https://json-schema.org/draft/2020-12/schema"
    type: object
    required: [type, title, summary, date]
    additionalProperties: false
    properties:
      type:
        const: direction
      title:
        type: string
        minLength: 1
      summary:
        type: string
        minLength: 1
      date:
        type: string
        format: date
      updates:
        type: array
        items:
          type: string
        uniqueItems: true

collection:
  display:
    name_field: title
    description_field: summary
  links:
    updates:
      validate_exists: true
---

# Direction

Where a part of the language or the implementation is going: the goal, the
decisions taken and the questions left open. It is not the spec. Each pull
request that implements a part of a direction changes the
[language](language.md) and [implementation](implementation.md) pages, and
the direction is trimmed to what still guides upcoming work.

`date` is the day the direction was written; the file name starts with it.
`updates` lists the spec pages the direction will change.
