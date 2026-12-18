Sent to the orchestrator for the optional session: `!` applies only to the expression immediately on its left; `??` and `has_value` check their operand as a whole. Fresh PR off `main`.

## Last open point before I split the work: casts from optional values

**Context.** You decided that a cast from an optional value needs `!`, and that `::` binds like `!`. With the new `!` rule, `::` also applies to the expression immediately on its left: `rows.bonus::float` means `rows.(bonus::float)`. A cast converts each element of a list, and its target type names the element: in `zs::float?`, `float?` is the type of each element.

Sample data, as before:

```
rows : list(struct{name: text, mark: int, bonus: int?})
rows = [ {name: "Ann", mark: 7, bonus: 2},
         {name: "Bob", mark: 8, bonus: null} ]

zs : list(int?)?      zs = [1, null]      -- present, one null element
zn : list(int?)?      zn = null           -- the list itself is null
```

**Recommendation, for confirmation:**

- A cast to a type that is not optional needs a value that is not optional:
  `bonus::float` is an annotation error; write `bonus!::float`.
- A cast to an optional type accepts null and gives null for it:
  `bonus::float?`.
- `::?` gives null where the value is null or does not convert:
  `bonus::?float`.

| Query | Result |
| --- | --- |
| `rows.bonus::float` | annotation error: `bonus` is optional; write `rows.bonus!::float` or `rows.bonus::float?` |
| `rows.bonus!::float` | raises on Bob's row |
| `rows.bonus::float?` | `[2.0, null]` |
| `rows.bonus::?float` | `[2.0, null]` |

## Decision for you: a list that may itself be null

`zs` has two places that may be null: the list, and each element. The rule above covers the elements. For the list, two choices:

- **A null list gives null.** The cast passes the list's `?` through, as `+` does today (`zn + 1` is null). Only the elements must match the target.
- **The list needs `!` too.** A cast on an optional list is an annotation error until the list is checked: `zs!::float?`.

| Query | A null list gives null | The list needs `!` too |
| --- | --- | --- |
| `zs::float?` | `[1.0, null]`, type `list(float?)?` | annotation error; write `zs!::float?` |
| `zn::float?` | null | annotation error; write `zn!::float?` (raises: `zn` is null) |
| `zs!::float?` | `[1.0, null]`, type `list(float?)` | same |
| `zs::float` | annotation error: the elements are optional | annotation error |
| `zs!.(it!::float)` | raises on the null element | same |

**Recommendation: a null list gives null.** The target type names the elements, not the list, so the cast says nothing about the list, and every other operation on a list passes its `?` through the same way. What is lost: `zs::float?` does not show that `zs` itself may be null; the result type `list(float?)?` does.
