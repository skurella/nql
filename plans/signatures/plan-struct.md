# Plan: `struct(name: T, …)`, a scalar function on types (draft)

Base: branch `list-type-function`.

## Owner decisions (settled)

- `struct` is an ordinary scalar function on type values, built as a
  `FunctionNode`, with one *variadic* parameter (one that takes any number
  of arguments, none included) passed by name. No dedicated LQP node.
- A struct type is written only `struct(name: text)`; docs stop writing
  `struct{name: text}`.
- Plan text: `function struct (name: %0, mark: %1)`.
- `struct()` is the type of the empty struct `{}`.
- An argument written `it: value` is a parse error in every call, with the
  text a field called `it` gets ("'it' is a reserved word and cannot name a
  field"). Owner: "Since `it` isn't widely supported, let's have a parse
  error. Easy to undo in the future if we want to support `it` everywhere."

## Open

- `list(item: int)`: a parameter passed by position given by name; today
  "function 'list' has no parameter 'item'", which is false.
- Carried from the refactor plan: how the expanded variadic parameters reach
  the `FunctionNode` (extend `SignatureChoice`, or a call signature), with
  the binder's result feeding signature choice.
