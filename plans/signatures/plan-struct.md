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
- Giving a parameter passed by position by name stays an error, with a true
  text: `list(item: int)` → "parameter 'item' of function 'list' is passed by
  position" (likewise `count(operand: [1, 2])`). It lands in the `list(T)`
  branch (#182), not here; this plan assumes it.

## Open

- Carried from the refactor plan: how the expanded variadic parameters reach
  the `FunctionNode` (extend `SignatureChoice`, or a call signature), with
  the binder's result feeding signature choice.

## Plan

Paths are under `python/` of branch `list-type-function` at 18c0bf8, unless
they start with `docs/` or `web/`. `planner/arguments.py` has uncommitted
edits there (the "passed by position" error, #182); its line numbers are the
working tree's. Sections 1 to 5 are implementation; the language facts are in
section 6 and in the questions at the end.

### 1. A variadic parameter, and the signature a call uses

**`Parameter.variadic`** (`nql/functions/signatures.py:34-48`). A new field
with no default, so every construction states it: the helpers `_operands`,
`_operand`, `_item` (`nql/functions/default_catalog.py:113-128`),
`positional_parameter`, `named_parameter` (`nql/functions/declarations.py:198-206`)
and the tests' constructions.

```python
@dataclass(frozen=True)
class Parameter[Type]:
    name: str
    type: Type
    passed_by: PassedBy
    default: Default | None
    # Takes any number of arguments, none included, each named as the call
    # names it.
    variadic: bool
    # __post_init__, added: a variadic parameter is passed by name and has
    # no default.
```

Declaration checks, each an assert where the neighbouring ones are:

- `Signature.__post_init__` (`signatures.py:72-78`): a parameter is passed by
  position unless it is variadic; at most one is variadic, and it is last.
- `_check_list_parameters` (`declarations.py:177-195`): no parameter of a list
  function is variadic (none needs it yet).
- `_bound_alike` (`declarations.py:327-334`) also compares `variadic`.
- `check_signatures(…, minimum=1)` (`nql/functions/kernels.py:55`) stays:
  `struct` declares one parameter.

**`bind_arguments`** (`nql/planner/arguments.py:23-97`) expands the variadic
parameter, so everything after it sees one parameter per argument:

- Its checks keep their order and texts. "has no parameter" (lines 59-63) is
  skipped when the function has a variadic parameter; "is passed by position"
  (lines 54-58) still comes first.
- In the binding loop (lines 86-96), a variadic parameter gives one
  `BoundArgument` per named argument that no other parameter passed by name
  takes, in written order:
  `BoundArgument(Parameter(argument.name, parameter.type, PassedBy.NAME, None, variadic=False), argument.expr, given=True)`.
- So `_BuilderCall._bound_argument(name)` (`nql/planner/lqp/builder.py:640`)
  and `arguments()` (`:652`) work unchanged, and `struct(fields: int)` is a
  struct type with a field `fields`: the declared name `fields` is never
  matched against a call.

**The per-call record: a call signature (recommended over extending
`SignatureChoice`).** `SignatureChoice` also holds the conversions
(`signatures.py:98-118`), which `ScalarFunction.build` turns into `CastNode`s
before the node exists (`declarations.py:279-282`); a `FunctionNode` holding
the choice would record conversions its arguments no longer need. An
`AggregateNode` already holds a per-call record, `AggregateSignature`
(`kernels.py:85-97`).

```python
@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it: one parameter per argument
    of the call, a variadic parameter replaced by one parameter per argument
    it takes, each named as the call names it."""
    declared: Signature[Declarer, Apply]
    parameters: tuple[Parameter[PrimitiveType], ...]
    # __post_init__: none is variadic; each name once; those passed by
    # position come first and are `declared`'s.
    # Properties: parameter_types (of `parameters`); result, apply and
    # declared_by (of `declared`).

class Signature:
    def for_call(
        self, bound: tuple[Parameter[object], ...]
    ) -> CallSignature[Declarer, Apply] | None:
        """This signature for a call whose arguments `bind_arguments` bound
        to `bound`: each of `bound` with this signature's type for it, the
        declared parameter of its name or else the variadic one. None where
        the call binds another of the function's parameter lists: `bound`
        has another number of parameters passed by position."""
```

The binder's result feeds signature choice:

- `Argument` (`declarations.py:53-58`) gains `parameter: Parameter[object]`,
  the bound argument's; `_BuilderCall.argument` (`builder.py:643-650`) fills it.
- `choose_signature(signatures, bound, arguments, type_catalog)`
  (`signatures.py:130-170`): the candidates are `signature.for_call(bound)`
  where not None, replacing the count filter (lines 142-144).
  `SignatureChoice.signature` is the `CallSignature`.
- Callers: `ScalarFunction.build` (`declarations.py:265`) passes its
  arguments' parameters; `ScalarAggregateFunction.signature_for`
  (`declarations.py:450`) passes `self.parameters`, whose names its
  signatures share (`declarations.py:436-442`).
- `FunctionNode.signature: CallSignature[ScalarOp, ScalarApply]`
  (`nql/planner/lqp/__init__.py:437-478`): the "is one of the function's"
  assert (lines 452-456) checks `signature.declared`; the argument-types
  assert (lines 457-461) is unchanged, now over one parameter per argument.
- Unchanged readers, through the properties: the visitor's slot roles
  (`nql/planner/lqp/visitor.py:47-51`), the plan graph's `detail`
  (`nql/tooling/plan_graph.py:103-104`), the executor's `signature.apply`
  and `signature.declared_by` (`nql/exec/executor.py:332-340`).

### 2. The kernel gets arguments passed by name by keyword

`_pointwise` and `_apply_per_row` (`executor.py:12-58`) stay as they are. The
`FunctionNode` case (`executor.py:332-340`) wraps the kernel:

```python
names = tuple(p.name for p in signature.parameters if p.passed_by is PassedBy.NAME)
positional = len(arguments) - len(names)

def apply(*elements: Value) -> Value:
    named = dict(zip(names, elements[positional:], strict=True))
    return signature.apply(*elements[:positional], **named)
```

- A Python `**fields` keeps the written order, so `struct`'s kernel sees its
  fields in the order of the call:
  `def _struct_of(**fields: TypeValue) -> Value`.
- Null and error elements are still handled before the kernel runs
  (`executor.py:50-56`), per argument: `struct(a: (int?)?)` is the execution
  error "type 'int?' is already optional".
- `_typed` (`default_catalog.py:42-57`) also takes and checks `**named`.

### 3. No arguments: `struct()`

- `ScalarFunction.build` (`declarations.py:251-324`): with no arguments its
  no-list case (lines 295-297) would put the node at the context K with
  nothing to give it K's rows; `_apply_per_row` would zip nothing and give
  `[]`. Instead a call without arguments builds its `FunctionNode` at `()`,
  one value, and lifts it to K as a literal is lifted
  (`builder.py:198-208`, `_lift_to_context` at `:474-485`).
- `Call` gains `lift_to_context(value: LQPNode, span: Span) -> LQPNode`: one
  value, the same in every row of K, zip depth 0. `_BuilderCall` implements it
  with `_lift_to_context(value, 0, self._scope.context, span)`.
- `FunctionNode.__post_init__`: `assert self.arguments` (line 448) becomes
  "with no arguments, the output's cardinality is `()`".
- Expected plans (`rows` is the casts catalog's table):

  ```
  struct()         %0 = function struct () : type
  rows.(struct())  %0 = function struct () : type
                   %1 = scan 'rows' : {…} @ (A,)
                   %2 = lift %0 to %1 zip_depth 0 : type @ (A,)
  ```
- Check that the node and its lift both get the call's span
  (`_CallSpanVisitor`, `builder.py:575-577`).

### 4. `StructKind` (`nql/values.py:11-35`)

```python
@dataclass(frozen=True)
class StructKind:
    """The kind of a struct type as a value: its fields in order, each name
    once."""
    fields: tuple[tuple[str, TypeValue], ...]

class TypeValue:
    kind: PrimitiveType | ListKind | StructKind
```

- `fields` is `StructType`'s name for the same fact
  (`nql/types/element.py:39-40`); a tuple of pairs keeps the value hashable.
- `__str__` gains a case: `struct(name: text, mark: int)`, `struct()`,
  `struct(a: int)?`, `struct(a: list(struct(b: text?))?)`. `to_json_value`
  (`values.py:81-84`), the plan text's literal (`nql/planner/lqp/format.py:86-87`)
  and `_nql_literal` (`plan_graph.py:18-23`) read the text and need no change.
- Catalog (`default_catalog.py`, beside `list` at `:248-252`):

  ```python
  def _fields(element: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
      """The parameter of `struct`: the type of each field, by the field's name."""
      return (Parameter("fields", element, PassedBy.NAME, None, variadic=True),)

  def _struct_of(**fields: TypeValue) -> Value:
      return TypeValue(StructKind(tuple(fields.items())), optional=False)

  "struct": ScalarFunction(
      "struct",
      (Signature(_fields(TYPE), TYPE, _typed(TypeValue, _struct_of)),),
      takes_null_and_error_elements=False,
  ),
  ```
- `struct` is already reserved (`nql/types/catalog.py:19`), so bare `struct`
  keeps today's error (`tests/queries.py:1898`).

### 5. Plan text and plan graph

- `format.py:109-111` writes an argument passed by name with its name:
  `function struct (name: %0, mark: %1)`, `function struct ()`;
  `function + (%2, %3)` is unchanged.
- `tests/plan_checks.py:25-43` reads the `%N` references of a line in order,
  so it holds.
- Plan graph: nothing to change. The edge roles are the call signature's
  parameter names, so the field names (`visitor.py:47-51`,
  `plan_graph.py:139-146`). `web/components/PlanGraph.tsx:183` shows a
  function's roles when it has several inputs; check `struct(name: text, mark:
  int)` in the playground, and with one field (no role shown, as for a unary
  operator).

### 6. What queries give

On the casts catalog. Texts in the right column come from existing code,
cited.

| Query | Result |
| --- | --- |
| `struct(name: text, mark: int)` | `struct(name: text, mark: int)` |
| `struct(mark: int, name: text)` | `struct(mark: int, name: text)` |
| `struct()` | `struct()` |
| `struct(a: list(struct(b: text?))?)?` | `struct(a: list(struct(b: text?))?)?` |
| `struct(it: int)`, `list(it: int)`, `group(rows, it: {name})` | parse error: 'it' is a reserved word and cannot name a field (today the last two: annotation error "function … has no parameter 'it'") |
| `struct(a: int, a: text)` | annotation error: duplicate argument 'a' (`arguments.py`, `_check_unique_named_arguments`) |
| `struct(int)` | annotation error: function 'struct' takes 0 positional arguments, got 1 (`arguments.py:69-77`) |
| `struct(a: 3)` | annotation error: function 'struct' not supported for this type (`declarations.py:266-267`) |
| `struct(a: 3, b: int)` | annotation error: function 'struct' not supported for these types |
| `struct(a: [int, text], b: bool)` | `[struct(a: int, b: bool), struct(a: text, b: bool)]` |
| `struct(a: [int, text], b: [bool])` | annotation error: function 'struct' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price) (`declarations.py:304-310`) |
| `struct(a: (int?)?)` | execution error: type 'int?' is already optional |
| `{t: struct(a: (int?)?), n: 1}.n` | `1` |

**`it:` in the parser.** `named_arg` (`nql/planner/parser.py:265-269`) calls
`self._reject_it(name_tok, "field")`, as `named_field` does (`:97-99`); the
error's span is the name. `docs/language/it-and-binders.md:47` gains "or an
argument"; the comment at `tests/planner/test_parser.py:595` follows.

### 7. Docs

- `docs/language/primitives.md:23-38` (types as values): `struct(name: T, …)`
  gives a struct type with those fields in the written order, `struct()` the
  type of `{}`; it is a scalar function like `list`. Three example lines.
- `docs/language/functions.md:27-34`: "Scalar functions other than `list`"
  names `struct` too; one sentence that `struct` takes any number of named
  arguments, each naming a field.
- `docs/language/data-model.md:40-43`: drop "or `struct{name: text}`" and
  "The pages use both spellings" as far as it concerns structs.
- `struct{…}` to `struct(…)`, nothing else changed on the line:
  `docs/language/structs.md:14`, `field-access.md:14`,
  `optional-values.md:24,74,91`, `aggregates.md:105`,
  `error-propagation.md:33,50`; `docs/implementation/operator-cardinality.md:15`,
  `cardinality.md` (11 places), `worked-examples.md` (22), `lifts.md` (5).
  The implementation pages keep their own additions inside the parentheses
  (`struct(f: T @ R) @ C`, `struct(name, age) @ (A,)`, `struct(...)`).
- Code: no comment or docstring under `python/nql` or `web/` (generated files
  aside) writes `struct{`. The 1015 matches in
  `web/tests/playground-snapshots.test.mjs.snapshot` are that test's own
  one-line rendering of a type tree (`playground-snapshots.test.mjs:189-194`),
  not a struct type as a query writes it; left as it is.

### 8. Tests

- `TYPE_VALUE_QUERIES` (`tests/queries.py:1854-1937`): the queries of section
  6, and `struct(a: int)?`, `(struct(a: int)?)?`, `struct(fields: int)`,
  `struct(a: int,)`, `list(struct(a: int))`, `[struct(a: int), int]`,
  `{struct(a: int)}`, `struct(a: int) = struct(a: int)`,
  `[int, text].(struct(a: it, b: bool))`, `struct(a: [[int], [text, bool]])`,
  `struct(a: [])`, `struct(a: [int, text?]?)`, `struct(a: rows)`,
  `struct(a: {})`, `rows.(struct())`, `rows.(struct(a: int))`,
  `rows[mark > 1000].(struct())`, `rows.{name, t: struct(a: int)}`,
  `count(struct(a: [int, text]))`, `struct(struct: int)`,
  `{struct: 1}.(struct(a: int))`, `1 | struct => struct(a: int)`. The
  pointwise lists have different sizes, an empty one included.
- `tests/functions/test_signatures.py`: `Parameter`'s variadic checks; the
  `Signature` checks; `for_call` with and without a variadic parameter, and
  None for another count of positional parameters (`-` with one argument);
  `CallSignature`'s checks; the test at `:50` ("takes only parameters passed
  by position") is restated.
- `tests/planner/test_arguments.py` (new: `nql/planner/arguments.py` has no
  test file of its own; today's binding tests are in
  `tests/planner/lqp/test_annotator.py`): expansion in written order, none,
  duplicates, a positional argument.
- `tests/planner/lqp/test_lqp_nodes.py`: a `FunctionNode` with no arguments
  must be at `()`. `tests/planner/lqp/test_format.py`: the plan text of
  arguments passed by name. `tests/exec/test_executor/`: arguments reach the
  kernel by keyword in written order; a null or error argument.
  `tests/test_values.py:8,31`: `StructKind`'s text and JSON.
  `tests/planner/test_parser.py:595-613`: `f(it: 1)`.
- Snapshots: `--snapshot-update` without `-n`/`-k`; `npm run
  test:update-snapshots` in `web/`.
- `tools/querydiff.py compare <base>`: for the `it:` change, differences only
  in queries with an argument named `it`, moving from annotation error to
  parse error; for the variadic machinery, none; for `struct`, only queries
  that call `struct`, moving from "unknown function 'struct'" to the results
  above. The generators write no call of `struct`, so the report says so and
  relies on the family; no generator is added.

### 9. How it is split

Four PRs, each small enough to review alone:

1. **An argument cannot be named `it`.** The parser change of section 6 with
   its test and doc line. Independent of the rest.
2. **A variadic parameter passed by name** (sections 1, 2, 3 and 5). No
   function of the default catalog uses it, so no query changes and
   querydiff reports nothing; it is checked through a test catalog, as the
   three-parameter `clamp` checked scalar functions of any number of
   arguments. Commits in order: the call signature with `choose_signature`
   fed by the bound parameters (no variadic yet); `variadic` and the binder's
   expansion; arguments by keyword and the plan text; no arguments.
3. **`struct(name: T, …)`** (sections 4, 6, 8 and the first two doc items of
   section 7): the kind, the catalog entry, the queries.
4. **Docs write a struct type `struct(name: text)`** (the rest of section 7):
   `.md` only, so CI skips the Python and web jobs. It can merge at any time.

The call signature is not its own refactor PR: without `variadic` nothing can
check it, as the refactor plan's review found. It is the first commit of
PR 2, where `for_call` is tested in the same PR.

## Assumptions for the reviewer to question

Implementation choices made in this plan, none settled by the owner:

- A call signature (`CallSignature`) rather than a wider `SignatureChoice`.
- `for_call` takes the binder's parameters, rather than both the binder and
  signature choice calling one shared expansion function.
- `Argument.parameter` as the way a function's `build` sees what the binder
  bound.
- A call with no arguments is a node at `()` lifted to K, rather than a
  `FunctionNode` that holds the context's input as a `ProjectionNode` does.
- `StructKind.fields` as a tuple of pairs rather than a record per field.
- The declared name `fields` of `struct`'s parameter; `_struct_of`, `_fields`.
- List functions take no variadic parameter yet.

## Questions for the owner

1. **Language semantics.** `struct(a: int, a: text)` gives "duplicate
   argument 'a'", the text of any call. A struct literal `{a: 1, a: 2}` has
   its own text for a duplicate field. Keep the call's text (this plan), or
   should `struct` say "field"?
2. **Language semantics.** `struct(a: int,)`: the grammar allows a trailing
   comma in any call (`nql/planner/grammar.lark:78-79`), so this is
   `struct(a: int)`. Stated here only because it is new for a type.
3. **Implementation (plan display).** The plan text writes a struct type as
   `{name: text}` (`format.py:32-33`), e.g. `projection {} : {}`. "A struct
   type is written only `struct(name: text)`" is taken here to cover docs and
   type values, not the plan's types. Should the plan's types change too? It
   would be its own PR: every snapshot with a struct changes.
4. **Implementation (process).** Is the four-PR split right, in particular
   PR 2 landing the variadic parameter before any function of the default
   catalog uses it?
