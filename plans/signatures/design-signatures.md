# Signatures, variadic parameters and type constructors: design

Design only. Nothing in the repo was edited. Checkout read: `origin/main` at 12a924d
(`/tmp/claude-0/-home-user-nql/e36465d8-d410-5e09-9561-0da837531fd0/scratchpad/wt-sig-design`).
Paths below are relative to that checkout's `python/` unless they start with `docs/`.

Each part is marked **context**, **recommendation**, or **decision for the owner**; each decision is
marked **language** (the spec states it) or **implementation** (the spec does not).

## 1. Summary

1. **`list(T)` needs no new mechanism (context, verified).** A scalar function called by name with
   one positional `type` parameter is already expressible with today's `Signature` and call path. I
   declared it in a scratch catalog on unmodified `main`: `list(list(int?))?` builds two
   `FunctionNode`s and gives `list(list(int?))?`. Only `TypeValue` must widen.
2. **`struct(name: text, mark: int)` needs one new notion: a variadic parameter (recommendation).** A
   parameter that takes any number of arguments instead of exactly one. It is one concept, a flag on a
   parameter, and it crosses the distinction `main` already has between parameters passed by position
   and parameters passed by name (`functions/declarations.py:197-198`). `struct` declares one variadic
   parameter passed by name; a type-level `union(int, text)` would declare one passed by position.
3. **A call resolves a declared signature to a call signature (recommendation).** A call signature is
   a declared signature with its variadic parameter replaced by one ordinary parameter per argument of
   the call. `FunctionNode` holds the call signature, so its invariant, the LQP visitor's slot roles
   and the executor keep reading "one parameter per argument", as today. This is the same step generic
   signatures need (a declared signature with type variables replaced), and `main` already has it for
   aggregates (`AggregateSignature`, `functions/kernels.py:84`).
4. **Cleanup target (recommendation).** One `Parameter` record (name, type, how it is passed, variadic,
   scoping, default) replaces the parallel tuples `Signature.parameters` / `parameter_names`
   (`functions/signatures.py:28,31`) and the classes `Parameter` / `NamedParameter`
   (`functions/declarations.py:70-89`). One `bind_arguments` replaces today's `bind_arguments` and
   `bind_scalar_arguments` (`planner/arguments.py:9,51`). One `Call` implementation in the builder
   replaces the closure classes `_ScalarCall` and `_Call` (`planner/lqp/builder.py:343,642`).
   `ScalarFunction.build` becomes one path for any number of arguments.
5. **Checked on a scratch prototype (context).** About 150 lines over a copy of `nql/` (not kept, not
   in the repo): `list`, `struct` with a variadic named parameter, a call signature in `FunctionNode`,
   and a `ScalarFunction.build` for any number of arguments. All 1419 snapshots of `tests/planner/snapshot` and
   `tests/tooling` pass unchanged; the 46 failing tests are unit tests that construct `Signature` and
   `FunctionNode` by hand. Results of 29 probe queries are in section 5.
6. **Order (recommendation).** Variadic parameters first, generics later. They share the call
   signature and do not need to land together. Six small PRs, four of them refactors (section 11).

## 2. What `main` has today (context)

**Two descriptions of parameters, in two shapes.**

- A `Signature` holds `parameters: tuple[PrimitiveType, ...]` (the element types) and
  `parameter_names: tuple[str, ...]`, two parallel tuples tied by an assert
  (`functions/signatures.py:28-40`).
- A `ListFunction` subclass holds `positional_parameters` and `named_parameters` as class variables
  of `Parameter(name, scoping, example)` and `NamedParameter(default)`
  (`functions/declarations.py:70-89,200-201`). No types.
- `ScalarAggregateFunction` has both and asserts they name the parameter alike
  (`functions/declarations.py:400-405`).

**Two functions that bind arguments.** `bind_arguments` binds a list function's call by position
and name and synthesizes defaults (`planner/arguments.py:9-48`). `bind_scalar_arguments` rejects every named argument and
checks the count against the signatures' lengths (`planner/arguments.py:51-67`).

**Two `Call` classes, each half of the ABC.** `Call` (`functions/declarations.py:101-175`) has
eleven members. The builder's `_ScalarCall` implements `positional_arguments`, `lift`, `cast` and
raises `AssertionError` for `argument`, `uses_default_argument`, `apply_argument`, `function_span`
(`planner/lqp/builder.py:343-391`). `_Call` implements those four and raises for
`positional_arguments` and `lift` (`planner/lqp/builder.py:642-730`). `_visit_call` branches on the
function's class to pick one (`planner/lqp/builder.py:616-625`).

**A scalar function is unary or binary.** `ScalarOp` checks arities `{1, 2}`
(`functions/kernels.py:54`); `ScalarFunction.build` matches on one or two arguments and has a
separate `_build_binary` (`functions/declarations.py:239-298`), though its docstring already states
the rule for any number: "at most one of its arguments a list in each row of the context K"
(`functions/declarations.py:206-208`), as does the language-evolution direction
(`docs/directions/2026-11-10-language-evolution.md:59`).

**Choosing a signature starts with an arity filter.** `choose_signature` keeps "those with as many
parameters as there are arguments" (`functions/signatures.py:98-100`), then counts conversions.

**`FunctionNode` zips arguments with the signature.** It asserts the arguments' element kinds equal
`signature.parameters` (`planner/lqp/__init__.py:456-460`); the visitor names each slot by
`signature.parameter_names` (`planner/lqp/visitor.py:47-51`); the executor calls
`signature.apply(*elements)` pointwise (`exec/executor.py:332-341`).

**A resolved signature already exists, for aggregates.** `Aggregate.signature_for(element)` gives an
`AggregateSignature` for one call, which `AggregateNode` holds (`functions/kernels.py:59-96`).
`count` and `single` write theirs by hand (`functions/declarations.py:440-473`): they are generic
signatures (`count(list(T)) -> int`, `single(list(T)) -> T`) written as code.

**Types as values.** `TypeValue(kind: PrimitiveType, optional)` (`nql/values.py:12-22`); a type name
resolves to a `LiteralNode` (`planner/scope.py:110-119`); postfix `?` is a scalar function on `type`
(`functions/default_catalog.py:227-231`). `struct` and `list` are already reserved names
(`types/catalog.py:19`).

## 3. Assumptions in the brief that I checked

1. **"`list` and `struct` both need the new mechanism."** Only `struct` does. See summary item 1.
2. **"`struct` takes named arguments, so `Signature` needs varargs."** There is a real alternative:
   `struct` takes one argument that is a struct of types, `struct({name: text, mark: int})`.
   `{name: text, mark: int}` is already a value on `main` (ran: `{name: "text", mark: "int"}` in
   JSON). Section 8 compares; I still recommend the variadic parameter.
3. **"Positional and named varargs: one concept or two?"** One. `main` already separates parameters
   passed by position from parameters passed by name; "variadic" is a second, independent fact about
   a parameter. They differ in two details only: where the expanded parameters' names come from
   (the call's argument names, or a position), and that only the named kind lets the call choose
   names.
4. **"Does `struct`'s field order matter?"** Yes, and it is already language semantics: "A struct
   type is an ordered sequence of uniquely named fields" (`docs/language/structs.md:10`), `same_kind`
   compares field names in order (`types/type.py:97-110`), and a list literal's elements must be
   structs "with the same field names in the same order" (`docs/language/lists.md:40`). So a variadic
   parameter passed by name gives its arguments to the kernel in the written order, unlike ordinary
   named arguments, whose order means nothing (`group(x, into: {…}, by: {…})`).
5. **"`union(T, T, …) -> T`."** If `union` is the planned combination of tables
   (`docs/language/union.md`), it takes its inputs whole, so it is a list function, not a scalar
   function, and would not be a `FunctionNode`. On `main`, `flatten([rows.mark, [8, 9]])` already
   gives `[7, 8, 8, 9]` (ran): a list literal plus `flatten` is `union all` today. If `union` is a
   type constructor (`union(int, text)`), it is a scalar function `type, … -> type` and needs no
   generics. Section 6 declares both. **Decision for the owner (language): which was meant.**
6. **"Sum types: a match function with one named argument per alternative."** Its cases are applied
   to the alternative's value, as `group` applies `by:` to an element, so they are `FUNCTION`-scoped
   arguments of a function that types its call itself (like `GroupFunction`). So "variadic" must be a
   fact of `Parameter`, usable by every `Function`, not only of scalar signatures.

## 4. The recommended design, component by component

New terms, each defined once:

- **Variadic parameter**: a parameter that takes any number of arguments, none included, where an
  ordinary parameter takes exactly one. Passed by position, it takes the positional arguments left
  after the ordinary positional parameters have theirs. Passed by name, it takes the named arguments whose names no
  other parameter has.
- **Call signature**: a declared signature as one call uses it: each variadic parameter replaced by
  one ordinary parameter per argument it takes. (With generics, also each type variable replaced by
  a type.)
- **Hand-typed function**: shorthand here for a function whose `build` types its call itself rather
  than through declared signatures: `group`, `flatten`, `has_value`, `count`, `single`.
- **Expanding** a list of parameters for a call: computing those ordinary parameters from the number
  of positional arguments and the names of the named arguments the call writes.

### 4.1 `Parameter` (implementation)

**Purpose.** The one record of everything declared about a parameter. Replaces
`Signature.parameters` + `parameter_names`, `declarations.Parameter`, `NamedParameter`, and the
split into `positional_parameters` / `named_parameters`.

**Where.** `functions/signatures.py`, with `Scoping` and `Default`, which move from
`functions/declarations.py:48-67` (signatures cannot import declarations).

**What it holds.**

```python
class PassedBy(Enum):
    """How a call gives a parameter its argument."""
    POSITION = "position"   # by position only: an operator's operands, `count(orders)`
    NAME = "name"           # by name only: `by:` of `group`


@dataclass(frozen=True)
class Parameter[Type]:
    """One parameter of a function or of one of its signatures."""
    name: str
    # In a `Signature`, the element type (`PrimitiveType`). None for a
    # function whose `build` types the call itself (`group`, `count`).
    type: Type
    passed_by: PassedBy
    # Takes any number of arguments, none included. Added by the `struct` PR.
    variadic: bool
    scoping: Scoping
    # The argument of a call that leaves the parameter out; None: required.
    default: Default | None
    # Shown when a `FUNCTION` argument is not a struct.
    example: str
```

`Parameter` is generic in its type, as `Signature` already is in its declarer and kernel
(`functions/signatures.py:14`): a signature has `Parameter[PrimitiveType]`, a hand-typed function
`Parameter[None]`, and generics later make a declared signature's `Parameter[TypePattern]` while a
call signature keeps concrete types. The plainer variant is `type: PrimitiveType | None`; it costs a
narrowing assert wherever a signature's type is read.

**Invariants, checked where a list of parameters is declared** (`Signature.__post_init__`, and the
`Function` for a hand-typed list): names unique (today `functions/signatures.py:38`); parameters
passed by position come before those passed by name, as arguments do in the grammar
(`planner/grammar.lark:78-79`); at most one variadic parameter per `PassedBy`, last of its kind; a
variadic parameter has no default.

**Who creates it.** The declarations: `functions/default_catalog.py` through small helpers (it
already builds signatures through helpers, `default_catalog.py:113-146`), and each hand-typed
function's class. `expand` creates the ordinary parameters of a call signature.

**Who reads it.** `bind_arguments` (`name`, `passed_by`, `variadic`, `default`); the builder's `Call`
(`scoping`, `example`); `choose_signature` and `FunctionNode` (`type`); the LQP visitor (`name`, the
slot's role); the executor (`passed_by`).

### 4.2 `Signature` (implementation)

**Purpose.** Unchanged: a scalar function or aggregate declared for one list of parameter element
types, with its kernel.

**What changes.** `parameters` becomes `tuple[Parameter[PrimitiveType], ...]`; `parameter_names`
goes (a property can derive it). It gains `for_call`.

```python
@dataclass(frozen=True)
class Signature[Declarer, Apply]:
    parameters: tuple[Parameter[PrimitiveType], ...]
    result: PrimitiveType
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)

    def for_call(
        self, positional: int, named: tuple[str, ...]
    ) -> CallSignature[Declarer, Apply] | None:
        """This signature for a call that writes `positional` positional
        arguments and the named arguments `named`, in that order; None
        where the call's arguments do not bind to its parameters."""


def expand[Type](
    parameters: tuple[Parameter[Type], ...], positional: int, named: tuple[str, ...]
) -> tuple[Parameter[Type], ...] | None:
    """One ordinary parameter per argument: the positional parameters, the
    variadic positional one once per further positional argument, the named
    parameters in declared order (a left-out one with a default included),
    then the variadic named one once per remaining name, in written order,
    each named as the call names it. None where the arguments do not bind."""
```

`expand` is the one place that knows how arguments meet parameters. `bind_arguments` uses it on any
function's parameters; `Signature.for_call` uses it on its own.

**Who creates it / reads it.** As today: declared in `default_catalog.py` and tests; read by
`choose_signature`, by `ScalarOp` and `ScalarAggregateFunction` when they check and bind their
signatures.

### 4.3 `CallSignature` (implementation)

**Purpose.** What `FunctionNode` holds and every reader of a node uses: exactly one ordinary
parameter per argument. Readers never see a variadic parameter.

```python
@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it: its variadic parameter
    replaced by one parameter per argument the call gives it."""
    declared: Signature[Declarer, Apply]
    # One per argument of the call, in argument order; none variadic.
    parameters: tuple[Parameter[PrimitiveType], ...]
    # result, apply and declared_by are the declared signature's.
```

For a signature without a variadic parameter, `parameters` is `declared.parameters`.

**Who creates it.** `Signature.for_call`, called by `choose_signature`: its arity filter
(`functions/signatures.py:98-100`) becomes "the signatures the call's arguments bind to", and
`SignatureChoice.signature` becomes the call signature.

**Who reads it.**

- `ScalarFunction.build`, to cast and lift the arguments in parameter order.
- `FunctionNode.__post_init__`: unchanged in meaning (arguments' element kinds are the parameters'
  types; the declared signature is one of the function's).
- The LQP visitor: `Slot("arguments", parameter.name, argument)`, unchanged
  (`planner/lqp/visitor.py:47-51`). For `struct(name: text, mark: int)` the roles are `name` and
  `mark`.
- The executor: an argument whose parameter is passed by name reaches the kernel by keyword, the
  others by position, so a kernel's Python signature mirrors its NQL signature:

  ```python
  def _struct_type(**fields: TypeValue) -> Value: ...     # struct(name: text, mark: int)
  def _list_type(element: TypeValue) -> Value: ...        # list(int)
  def _union_type(*alternatives: TypeValue) -> Value: ... # union(int, text), later
  ```

  Python keeps keyword order, so `_struct_type` sees the fields in the written order. Error
  propagation is unchanged: `_pointwise` still checks every element before the kernel runs
  (`exec/executor.py:49-55`).

**Convergence (context, not this work).** `AggregateSignature` is the same idea for aggregates. When
generics land, `count` and `single` become declared signatures and `AggregateNode` can hold a
`CallSignature`; `CountFunction`, `SingleFunction` and `signature_for` go.

### 4.4 Binding: `planner/arguments.py` (implementation)

**Purpose.** One function binds the arguments a call writes to the parameters of any function,
operators included, before any argument is built.

```python
@dataclass(frozen=True)
class BoundArgument:
    """One argument of a call and the parameter it is for."""
    parameter: Parameter[object]      # ordinary: a variadic parameter is expanded
    expression: ast.Expression
    given: bool                       # False: a default `bind_arguments` synthesized


def bind_arguments(
    function: Function,
    positional: Sequence[ast.Expression],
    named: Sequence[ast.NamedArgument],
    span: Span,
) -> tuple[BoundArgument, ...]: ...
```

**What it reads.** `function.parameter_lists`, a new abstract property of `Function`: one list of
parameters per signature for a function declared by signatures (`-` has a list of one parameter and
lists of two), and the one list of a hand-typed function. It expands each list for the call and
raises today's errors where none binds: duplicate argument, `has no parameter 'x'`,
`takes 1 or 2 arguments, got 3` (`planner/arguments.py:22,31-33,63-66,75`).

**One rule that keeps it simple.** The lists of one function that a given call binds to must bind
it alike: two signatures either declare the same parameters apart from their types (every signature
of `+`), or cannot take the same call (`-` with one parameter and with two). `check_signatures`
asserts it when the function is declared.

**Who creates / reads.** The builder calls it once per call and hands the result to its `Call`.

### 4.5 `Call`: one API, one implementation (implementation)

**Purpose.** Unchanged: the call as a function's `build` sees it. What changes is that every member
works for every function.

| Member | Today | Target |
| --- | --- | --- |
| `span`, `context`, `type_catalog`, `cast`, `set_span` | both classes | unchanged |
| `argument(name)` | list functions only | the `VALUE` argument of the ordinary parameter `name`, built when first asked |
| `positional_arguments()` | scalar functions only | replaced by `arguments()`: every `VALUE` argument, positional then named, each built once |
| `lift(producer, donor, span)` | scalar functions only | every function |
| `uses_default_argument`, `apply_argument`, `function_span` | list functions only | every function |

`Argument` gains the name the call writes, None for a positional argument:
`Argument(name: str | None, lqp, span)`.

The builder has one module-level class implementing `Call` (it holds the builder, the bound
arguments, the scope and the span) and one method that every call goes through:

```python
def _call(self, function, positional, named, span, scope) -> lqp.LQPNode:
    bound = bind_arguments(function, positional, named, span)
    built_before_call = self._spans.nodes() | self._argument_inputs
    result = function.build(_BuilderCall(self, bound, scope, span))
    _CallSpanVisitor(self._spans, span, built_before_call).visit(result)
    assert all(id(b.expression) in self._built for b in bound if b.given)
    return result
```

`_visit_binary_expr`, `_visit_unary_expr` and `_visit_call` each resolve their function and call
`_call`; `_scalar_call`, the class match in `_visit_call` and `bind_scalar_arguments` go.
`_operator`'s arity check (`planner/lqp/builder.py:325-327`) becomes `bind_arguments`'s, worded for an operator.

### 4.6 `ScalarFunction.build`: any number of arguments (implementation)

One path replaces the unary case and `_build_binary` (`functions/declarations.py:239-298`):

```
arguments = call.arguments()
choose the signature by the arguments' names and element kinds
cast each argument its parameter takes converted
if more than one argument is a list in each row of K: annotation error
lift each other argument to the one that is a list, if any
output: the signature's result, optional where an argument is, with that argument's cardinality
no argument at all: build the node at () and lift it to K, as a literal is (builder.py:198-208)
```

For two arguments this builds the same lifts as today. On the prototype every corpus snapshot is
unchanged.

### 4.7 `FunctionNode` and the plan's display (implementation; display needs the owner's confirmation)

```python
@dataclass(eq=False)
class FunctionNode(AbstractLQPNode):
    signature: CallSignature[ScalarOp, ScalarApply]
    arguments: tuple[LQPNode, ...]     # one per parameter of the signature, in order
```

The assert "FunctionNode has no arguments" (`planner/lqp/__init__.py:448`) goes, for `struct()`.

Plan text today prints `function + %1 %3` (`planner/lqp/format.py:109-111`). The prototype printed
an argument passed by name with its name:

```
%0 = literal text : type
%1 = literal int : type
%2 = function struct name: %0 mark: %1 : type
```

The plan graph exports the same facts with no change: `kind`, `detail` (the function's name) and
one edge per slot whose role is the parameter's name (`tooling/plan_graph.py:103-104`).

### 4.8 `TypeValue` (implementation)

**Purpose.** A type as a value, now also a list type or a struct type. It stays free of alignments
("a type written in a query belongs to no list", `nql/values.py:15`), so it cannot reuse
`ListType`, which holds one (`types/element.py:52-58`).

```python
@dataclass(frozen=True)
class ListKind:
    item: TypeValue

@dataclass(frozen=True)
class StructKind:
    fields: tuple[tuple[str, TypeValue], ...]     # in order, names unique

@dataclass(frozen=True)
class TypeValue:
    kind: PrimitiveType | ListKind | StructKind
    optional: bool = field(kw_only=True)
```

Field names follow `NqlType`'s (`kind`, `optional`, `item`, `fields`). Its text stays "the type as a
query writes it": `list(int?)?`, `struct(name: text, mark: int)`, `struct()`. `_optional`
(`functions/default_catalog.py:149-154`) works unchanged on the new kinds: `list(int)?`.

**Who creates it.** `CatalogFrame.lookup` for a type name; the kernels of `?`, `list`, `struct`.
**Who reads it.** `__str__`, `to_json_value`, the plan text and graph; later a cast's target.

### 4.9 Declarations under the design

```python
# functions/default_catalog.py
def _positional(name: str, type: PrimitiveType) -> Parameter[PrimitiveType]:
    return Parameter(name, type, PassedBy.POSITION, variadic=False,
                     scoping=Scoping.VALUE, default=None, example="")

def _operands(left: PrimitiveType, right: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
    return (_positional("left", left), _positional("right", right))

def _arithmetic_signatures(operation):
    return (
        Signature(_operands(INT, INT), INT, _typed(int, operation)),
        Signature(_operands(FLOAT, FLOAT), FLOAT, _typed(float, operation)),
    )

SCALAR_FUNCTIONS = {
    "+": ScalarFunction("+", _arithmetic_signatures(operator.add),
                        takes_null_and_error_elements=False),
    "-": ScalarFunction("-", (
            *_arithmetic_signatures(operator.sub),
            Signature((_positional("operand", INT),), INT, _typed(int, operator.neg)),
            Signature((_positional("operand", FLOAT),), FLOAT, _typed(float, operator.neg)),
        ), takes_null_and_error_elements=False),
    "list": ScalarFunction("list", (
            Signature((_positional("element", TYPE),), TYPE, _typed(TypeValue, _list_type)),
        ), takes_null_and_error_elements=False),
    "struct": ScalarFunction("struct", (
            Signature((
                Parameter("fields", TYPE, PassedBy.NAME, variadic=True,
                          scoping=Scoping.VALUE, default=None, example=""),
            ), TYPE, _typed(TypeValue, _struct_type)),
        ), takes_null_and_error_elements=False),
}
```

```python
# functions/declarations.py
class AggregateFunction(ListFunction, Aggregate):
    parameters = (
        Parameter("operand", None, PassedBy.POSITION, variadic=False,
                  scoping=Scoping.VALUE, default=None, example=""),
    )

class GroupFunction(ListFunction):
    parameters = (
        Parameter("input", None, PassedBy.POSITION, variadic=False,
                  scoping=Scoping.VALUE, default=None, example=""),
        Parameter("by", None, PassedBy.NAME, variadic=False,
                  scoping=Scoping.FUNCTION, default=Default.ALL_FIELDS, example="{status}"),
        Parameter("into", None, PassedBy.NAME, variadic=False,
                  scoping=Scoping.FUNCTION, default=Default.IT_AS_VALUE, example="{n: count(it)}"),
    )
```

`count` stays `CountFunction("count", result=INT, apply=_apply_count, takes_error_elements=True)`:
its parameter is `AggregateFunction`'s. `tests/catalogs.py:350` already has the Python twin of the
`struct` kernel: `def _struct(**fields: NqlType) -> StructType`.

## 5. Results (context)

Data, the casts catalog of `tests/catalogs.py`:

```
rows : list(struct(name: text, mark: int, weight: float, bonus: int?, code: text))
rows = [ {name: "Ann", mark: 7, weight: 0.5, bonus: 2,    code: "12"},
         {name: "Bob", mark: 8, weight: 1.5, bonus: null, code: "x"} ]
```

"On `main`" was run on the checkout. "Recommended" was run on the scratch prototype. A type value
is written as its text.

| Query | On `main` | Recommended |
| --- | --- | --- |
| `list(int)` | annotation error: unknown function 'list' | `list(int)` |
| `list(list(int?))?` | annotation error: unknown function 'list' | `list(list(int?))?` |
| `struct(name: text, mark: int)` | annotation error: unknown function 'struct' | `struct(name: text, mark: int)` |
| `struct(mark: int, name: text)` | annotation error: unknown function 'struct' | `struct(mark: int, name: text)`, a different type |
| `list(struct(title: text, tags: list(text)))` | annotation error: unknown function 'list' | `list(struct(title: text, tags: list(text)))` |
| `struct(name: text, address: struct(street: text)?)` | annotation error: unknown function 'struct' | `struct(name: text, address: struct(street: text)?)` |
| `struct()` | annotation error: unknown function 'struct' | `struct()` |
| `struct(a: int, a: text)` | annotation error: unknown function 'struct' | annotation error: duplicate argument 'a' |
| `struct(a: 3)` | annotation error: unknown function 'struct' | annotation error: function 'struct' not supported for these types |
| `struct(int)` | annotation error: unknown function 'struct' | annotation error: function 'struct' takes 0 positional arguments, got 1 |
| `struct(a: (int?)?)` | annotation error: unknown function 'struct' | execution error: type 'int?' is already optional |
| `{t: struct(a: (int?)?), n: 1}.n` | annotation error: unknown function 'struct' | `1`: the result does not need the failed value |
| `[int, text].(struct(a: it, b: bool))` | annotation error: unknown function 'struct' | `[struct(a: int, b: bool), struct(a: text, b: bool)]`: pointwise, `bool` lifted |
| `struct(a: [int, text], b: [bool])` | annotation error: unknown function 'struct' | annotation error: function 'struct' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price) |
| `rows.{name, t: struct(a: int)}` | annotation error: unknown function 'struct' | `[{name: "Ann", t: struct(a: int)}, {name: "Bob", t: struct(a: int)}]` |
| `list(element: int)` | annotation error: unknown function 'list' | annotation error: function 'list' has no parameter 'element' |
| `rows.(mark + 1)` | `[8, 9]`; the plan ends `function + %1 %3 : int @ (A,)` | `[8, 9]`; the plan ends `function + %1 %3 : int @ (A,)` |
| `rows.mark + rows.mark` | annotation error: operator '+' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price) | annotation error: operator '+' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price) |
| `struct(it: int)` | annotation error: unknown function 'struct' | `struct(it: int)`; see sibling 3 in section 10 |

## 6. Future uses, declared under the design (context)

**A union type from positional arguments: `union(int, text)`.** A scalar function with a variadic
parameter passed by position; no generics.

```python
"union": ScalarFunction("union", (
        Signature((Parameter("alternatives", TYPE, PassedBy.POSITION, variadic=True, …),),
                  TYPE, _typed(TypeValue, _union_type)),      # def _union_type(*alternatives)
    ), takes_null_and_error_elements=False)
```

**A sum type with named alternatives: `union(circle: struct(radius: float), square: struct(side: float))`.**
The same declaration as `struct` with another kernel: one variadic parameter passed by name.

**A match over a sum type's value, one named argument per alternative.** A hand-typed `Function`,
like `GroupFunction`; its variadic parameter is `FUNCTION`-scoped:

```python
class MatchFunction(Function):
    parameters = (
        Parameter("value", None, PassedBy.POSITION, variadic=False, scoping=Scoping.VALUE, …),
        Parameter("cases", None, PassedBy.NAME, variadic=True, scoping=Scoping.FUNCTION,
                  default=None, example="{area: radius * radius}"),
    )
    def build(self, call):
        value = call.argument("value")
        # one case per alternative of the value's type, by name; each applied to
        # that alternative's value with call.apply_argument(<the case's name>, to=…)
```

`Call` needs one more member for it, the names the call writes for a variadic parameter. A
`FUNCTION` argument must be a struct today (`planner/lqp/builder.py:690-694`); a case that gives a
plain value needs that lifted, which the planned `recurse(start, c => c.subcategories)`
(`docs/language/recurse.md`) needs too.

**The table `union` as a list function: `union(xs, ys, zs)`.** Needs generics and a variadic
parameter together (section 7).

## 7. Generic signatures (recommendation and context)

**What generics change.** A declared parameter's type becomes a pattern that may hold type
variables (`T`, later `list(T)`); a call signature holds the types after substitution. Nothing else
in section 4 moves: `Parameter` already has the one `type` field, `CallSignature` is already what
nodes hold, and `choose_signature` already produces it.

**How a variadic parameter and a type variable combine.** Expansion comes first and needs no types:
`union(inputs: list(T), …) -> list(T)` for three arguments expands to three parameters of type
`list(T)`. Then one substitution for `T` must fit all three, so the arguments have one type: the
same rule a list literal applies to its elements with `common_type`
(`planner/lqp/builder.py:494-497`). `struct(fields: type, …) -> type` has no type variable: every
argument is a `type`, so it is not generic at all.

**What this leaves open.** A variadic parameter whose arguments each have their own type (a
value-level struct constructor, or typing `match` by a signature) needs one type variable per
expanded parameter. Because expansion precedes typing, that can be added later as a kind of type
variable without touching binding.

**Order (recommendation).** Variadic parameters first. `struct` needs them and needs no generics;
the call signature they introduce is the seam generics extend. Generics then touch
`Parameter.type`, `Signature.for_call` and `choose_signature`, and can move `count` and `single` to
declared signatures. Landing them together would put two changes to signature choice in one PR.

## 8. Alternatives

### 8.1 The call's argument names live on the node, not in a call signature

`FunctionNode` keeps the declared `Signature` and holds `arguments: tuple[tuple[str, LQPNode], ...]`,
as `ProjectionNode.fields` does.

- Gain: no `CallSignature` type; the smallest diff.
- Loss: every reader re-derives the expansion: `FunctionNode.__post_init__` to check the arguments
  against a variadic parameter, the visitor for roles, the executor to decide what goes by keyword.
  Generics need the resolved signature anyway (the result type comes from the substitution), so the
  type arrives one PR later and this layout is redone.

A variant of the recommendation keeps one class: `for_call` returns a `Signature` without variadic
parameters, linked to the one it expands. It saves a type and loses the guarantee, checked by
pyright, that a node never holds a variadic parameter.

### 8.2 No variadic parameter: `struct` takes one struct argument

`struct({name: text, mark: int})`: one positional argument whose type is a struct with every field
of type `type`. (A grammar convenience could let `struct{name: text}`, the spelling
`docs/language/data-model.md:41-43` also uses, mean the same; I do not propose it.)

| Query | Variadic parameter (recommended, ran on the prototype) | One struct argument (follows from the rules, not run) |
| --- | --- | --- |
| `struct(name: text, mark: int)` | `struct(name: text, mark: int)` | annotation error: function 'struct' has no parameter 'name' |
| `struct({name: text, mark: int})` | annotation error: function 'struct' takes 0 positional arguments, got 1 | `struct(name: text, mark: int)` |
| `struct()` and `struct({})` | `struct()`; annotation error for `struct({})` | annotation error for `struct()`; `struct()` for `struct({})` |
| `struct(a: int, a: text)` and `struct({a: int, a: text})` | annotation error: duplicate argument 'a' | annotation error: duplicate field 'a' |
| `struct(a: (int?)?)` and `struct({a: (int?)?})` | execution error from the standard per-argument check | execution error only if the kernel itself looks for an error value inside the struct |

- Gain: no new notion in signatures; names, order and duplicates follow struct literals; `*` and
  sibling fields work inside the argument.
- Loss: the parameter's type is "a struct whose fields are all `type`", which today's signatures
  cannot say (it needs generics or a hand-typed function). The argument is one struct element, so
  the per-argument rules of a scalar function (casts, the lift of the one-value-per-row arguments,
  null and error propagation) do not apply per field. And it does not serve `union(int, text)` or a
  future `coalesce(a, b, c)`, where positional arguments are separate values per row.

How languages in common use decide it: DuckDB writes `struct_pack(name := 'Ann', mark := 7)` and the
type `STRUCT(name VARCHAR, mark INTEGER)`; R constructors take named `...` (`list(a = 1, b = 2)`,
`data.frame(x = …)`); Python has `dict(a=1, b=2)` and `**kwargs`. PRQL and jq take the other side
and pass one tuple or object (`derive {total = price * quantity}`). The variadic form is the common
one for a constructor of a named record.

## 9. Naming (decision for the owner, implementation unless the docs use the word)

### How languages name and model it

| Language | By position | By name | What the callee gets |
| --- | --- | --- | --- |
| Python | `*args`; `inspect` calls the kind `VAR_POSITIONAL` | `**kwargs`; `VAR_KEYWORD` | A tuple and a dict that keeps the written order (PEP 468). One motivation for positional-only parameters (PEP 570) is that `**kwargs` can then take any name. |
| Kotlin | `vararg xs: T` | none | An array; one `vararg` per function; `*array` spreads at the call. |
| Swift | "variadic parameter" `xs: T...` | none; argument labels are fixed | An array. "Parameter packs" (`repeat each T`) are the separate, generic, per-argument-type feature. |
| Java | "varargs" `T... xs` | none | An array. |
| Scala | "repeated parameter" `xs: T*` | none | A `Seq`. |
| TypeScript | "rest parameter" `...xs: T[]` | none; an options object with an index signature | An array; variadic tuple types for per-argument types. |
| Go | "variadic function" `xs ...T` | none | A slice. |
| Ruby | "splat" `*args` | "double splat" `**opts` | An array and a hash. |
| R | `...` ("dots") | the same `...` | One notion for both; constructors read the names. |
| Rust | none for functions; macros repeat a pattern, `$( $name:ident : $ty:ty ),*` | the same repetition | Expanded at compile time into fixed code: the nearest analogue of a call signature. |
| C++ | "parameter pack" `Ts... xs` | none | Expanded at compile time, one type per argument. |
| Postgres | `VARIADIC xs int[]` | none | An array. |
| DuckDB | "varargs" (`list_value(1, 2, 3)`) | `struct_pack(a := 1, b := 2)` | The names become the struct's field names. |
| Substrait | "variadic" on the last argument, with a minimum count and whether the arguments share a type | "options", a fixed set | A spec-level declaration, read by planners. |
| EdgeQL | `VARIADIC` | `NAMED ONLY` (a fixed set) | The two existing NQL kinds, under these names. |

### Candidate names for the concept

| Name | Where it comes from | For | Against |
| --- | --- | --- | --- |
| **variadic** (recommended): `Parameter.variadic`, "a variadic parameter", "passed by position / by name" | C, Swift, Go, Postgres, Substrait, EdgeQL | An adjective of the parameter; composes with the two kinds `main` has ("a variadic parameter passed by name"); the usual word in query engines | Latinate; C's use has no type safety |
| rest | JavaScript, TypeScript | Reads well in a signature (`...fields`) | Says "what is left over", odd when it is the only parameter, as in `struct` |
| vararg, varargs | Kotlin, Java, DuckDB | Short, familiar to JVM users | Names the argument, not the parameter; always positional where it comes from |
| repeated | Scala, protobuf | Matches the expansion: the parameter is repeated once per argument, each with its type | "Repeated" under a different name each time is a stretch for the named kind |
| splat, star | Ruby, Python | Short | `*` already means "every field of the bound value" in a struct (`planner/ast.py:44-49`) |
| pack | C++, Swift | Right for one type per argument | Implies generics; better kept for that later feature |

**The two kinds.** I recommend no separate names: "a variadic parameter passed by position" and "a
variadic parameter passed by name", from `PassedBy`. Python's pair is the alternative
(`VAR_POSITIONAL` / `VAR_KEYWORD`); it would make two enum members out of what is one flag.

**Other new identifiers, each open to a better name:** `PassedBy` (from the docstrings' "passed by
position", "passed by name", `functions/declarations.py:86,197`); `CallSignature` (alternatives:
`SignatureInstance`, which fits generics better; `ExpandedSignature`, which fits only variadics);
`expand` / `for_call`; `ListKind` / `StructKind`; `Function.parameter_lists`; `Call.arguments()`.

## 10. Siblings found

1. **Error text of a scalar function called by name.** `ScalarFunction.build` words every error as
   an operator's (`functions/declarations.py:216-221`), and a test pins
   `unary 'neg' not supported for this type` (`tests/planner/lqp/test_annotator.py:353`). `list(3)`
   on `main` with a scratch `list` says `unary 'list' not supported for this type` (ran). The
   prototype said `function 'list' not supported for these types`. The two-lists error carries an
   operator's example for every function too (`e.g. items.(count * price)`, section 5).
2. **Zero arguments.** `struct()` is the first scalar call with none; a later `now()` is the same
   case. It is built at `()` and lifted to the context like a literal.
3. **`it` as a name.** `{it: 1}` is a parse error, "'it' is a reserved word and cannot name a field"
   (ran; `planner/parser.py:90-99`), but a named argument's name is not checked
   (`planner/parser.py:266-269`), so `struct(it: int)` gives a struct type no struct literal can
   have (ran on the prototype).
4. **`list(T)` with a further argument.** The casts direction expects `list` to take a property
   such as whether order is kept "as a further argument"
   (`docs/directions/2026-12-05-type-catalog-and-casts.md:394`). That is a parameter passed by name
   with a default on a scalar signature, which the single `Parameter` record allows and today's
   scalar path rejects (`planner/arguments.py:55-59`). `Default` today lists struct defaults only
   (`functions/declarations.py:48-55`).
5. **List literals.** `[e1, e2, …]` is the positional, one-type case: `ListLiteralNode` holds a
   tuple of elements, the visitor gives each slot its index as role
   (`planner/lqp/visitor.py:33-36`), and `common_type` unifies the elements. It keeps its own node
   (it mints a fresh alignment). The first variadic parameter passed by position can copy its slot
   roles.
6. **Struct literals and projections.** `ProjectionNode.fields` is the named, ordered, unique-name
   case, with the duplicate check in `_visit_struct` (`planner/lqp/builder.py:911-912`) next to the
   `duplicate argument` of `bind_arguments` (`planner/arguments.py:75`). Two texts for one fact, kept apart
   because one is a field and the other an argument.
7. **Two spellings of a struct type in the docs.** `struct(name: text)` and `struct{name: text}`
   (`docs/language/data-model.md:41-43`; the casts direction writes `struct{…}` throughout). Once
   `struct(…)` is a call, only one is a query.
8. **Planned functions with named arguments:** `sort(x, by: key)`, `prefix(x, of: v, into: {…})`,
   `recurse(start, step, traversal:, distinct:)`, `collate(name, "de")`. All fit `Parameter` as it
   is; none is variadic.
9. **Aggregates.** `ScalarAggregateFunction` keeps `Signature`s with one positional parameter; its
   assert that the names agree with the class's parameter (`functions/declarations.py:400-405`)
   compares two `Parameter` records after PR A below.

## 11. PR split (recommendation)

Refactors first, each in its own PR, each comparing the playground's outputs on `origin/main` and
the branch for every corpus and site query, and `querydiff compare origin/main`.

**A. Refactor: a signature's parameters are records.** `Parameter` (name, type, `passed_by`,
scoping, default, example), `PassedBy`, `Scoping` and `Default` in `functions/signatures.py`;
`Signature.parameters` holds them and `parameter_names` goes; `ListFunction` gets one `parameters`
tuple; `NamedParameter` goes. Mechanical edits to the roughly 30 `Signature(…)` constructions in eight
test files. No output change.

**B. Refactor: one `bind_arguments` and one `Call`.** `Function.parameter_lists`; one `bind_arguments`;
`Call.arguments()` replaces `positional_arguments()` and `Argument` gains `name`; the builder's
`_call` and its one `Call` class replace `_scalar_call`, `_ScalarCall`, `_Call` and the class match
in `_visit_call`. Error texts kept. No output change.

**C. Refactor: a scalar function takes any number of arguments.** One path in
`ScalarFunction.build`; the `{1, 2}` arity check goes from `ScalarOp`; the lifts and operator
cardinality pages state the rule for any number of arguments. No output change (prototype: 1419 snapshots
unchanged).

**D. `list(T)`.** `TypeValue` gains `ListKind`; `list` declared; the error text of a function
called by name (sibling 1). Language pages (`primitives.md`, `lists.md`, `functions.md`,
`operators.md`), the tour and the site's planned features. Needs C only for the error text; it
could land first with the text fixed locally.

**E. Refactor: a `FunctionNode` holds its call's signature.** `CallSignature`, `Signature.for_call`,
`choose_signature` returning it; `FunctionNode`, the visitor, the plan text, the plan graph and the
executor read it. No variadic parameter yet, so no output change.

**F. Variadic parameters and `struct(…)`.** `Parameter.variadic`, `expand`, `bind_arguments`, arguments
passed by name reaching the kernel by keyword, the plan text of a named argument (owner confirms
the display), `StructKind`, `struct` declared, `struct()`. Only the kind passed by name is
implemented; the kind passed by position lands with its first function, which also settles its slot
roles. Language pages (`functions.md`, `structs.md`, `data-model.md`, `primitives.md`), the tour and
the site. Per the repo's rule for a sizable feature, a spike checks every example of the page first;
the scratch prototype's patch is at
`/tmp/claude-0/-home-user-nql/e36465d8-d410-5e09-9561-0da837531fd0/scratchpad/spike_patch.py` as a
starting point.

Later, each its own effort: a variadic parameter passed by position with its first function;
generic signatures (then `count`, `single` and `AggregateSignature` move onto `CallSignature`);
`match`.

Assumptions of mine a reviewer should question: that B and C are separate PRs rather than one; that
D precedes E and F; that the design is recorded in a direction page before A (I would propose one,
`docs/directions/`, as a docs-only PR).

## 12. Decisions for the owner

Needed before PR D:

1. **(language)** A struct type is written `struct(name: text)`, and the pages stop writing
   `struct{name: text}`. Recommended, as decision 8 of the casts direction chose `list(T)` only. The
   plan's own type text (`{name: text} @ (A,)`, `planner/lqp/format.py:33`) is a separate notation
   and stays.
2. **(language, error text)** A function called by name that has no signature for its arguments
   says `function 'list' not supported for this type` (one argument) or `… these types`.

Needed before PR F:

3. **(language)** `struct()` is the type of the empty struct `{}`. Recommended: `{}` is a value
   (`docs/language/structs.md:14`).
4. **(language)** A parameter passed by position cannot be passed by name: `list(element: int)`
   stays an error, as on `main`. Recommended: it is what lets `struct` accept every field name.
   Python added positional-only parameters partly for the same reason.
5. **(language)** A named argument cannot be named `it`, as a field cannot (sibling 3).
   Recommended.
6. **(language)** A signature with a variadic parameter passed by name declares no other parameter
   passed by name, since that name could then not be a field. Recommended as an assert until a
   function needs otherwise.
7. **(display)** The plan text of an argument passed by name: `function struct name: %0 mark: %1`.
8. **(implementation)** The names in section 9: `variadic`, `PassedBy`, `CallSignature`.

Not needed yet:

9. **(language)** Which `union` the brief meant (section 3, item 5).
10. **(implementation)** `Parameter[Type]` generic, or `type: PrimitiveType | None`.

Context, not questions: field order in `struct(…)` is significant because struct types are ordered;
`struct(a: [int, text], b: [bool])` is an error because a scalar function lifts at most one
argument, both already the language's rules.
