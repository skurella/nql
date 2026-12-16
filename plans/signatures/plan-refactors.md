# Plan: signature and call refactors (a stack of four branches)

Base: `origin/main` at 8b8e68e. Each branch is stacked on the previous one.
None changes what any query plans, types, returns or errors with: each is
checked with the full Python chain, `tools/querydiff.py compare <base
branch>` (zero differences) and `npm run test:update-snapshots` in `web/`
(no snapshot diff).

Goal they prepare for (later PRs, not part of this plan): `list(T)` and
`struct(name: T, …)` as ordinary scalar functions on `type` values, built as
`FunctionNode`s; `struct` needs a *variadic* parameter (one that takes any
number of arguments, none included), passed by name. Later still: a variadic
parameter passed by position, generic signatures (`count(list(T)) -> int`).

## Owner decisions (settled)

- Distinct LQP nodes are for meaningful operations on data (optimizer
  matching). `list` and `struct` are scalar functions; aggregates, `group`,
  `flatten`, `has_value` keep their nodes.
- There is conceptually one kind of call; the duplication between the
  builder's two `Call` classes goes.
- The name is "variadic".
- **A parameter record does not say how its argument is evaluated** (no
  scoping): "That's precisely why individual functions build LQP nodes as
  they see fit - so *they* decide. In the future the question what an
  expression in an argument is applied to might be even more complex so
  let's be agnostic here."
- Plan text of a function's arguments: parentheses for every function,
  `function + (%2, %3)`, later `function struct (name: %0, mark: %1)`
  (a separate branch, not in this plan).
- Refactors land first, each in its own branch; then features on top.

## Branch 1: `parameters-are-records`

One record describes a parameter, for every function.

```python
# nql/functions/signatures.py
class PassedBy(Enum):
    """How a call gives a parameter its argument."""
    POSITION = "position"   # an operator's operands, `count(orders)`, `group`'s input
    NAME = "name"           # `by:` and `into:` of `group`

class Default(Enum): ...    # moved unchanged from declarations.py

@dataclass(frozen=True)
class Parameter[Type]:
    """A parameter of a function or of one of its signatures."""
    name: str
    # In a signature, the element type it takes; None for a list function,
    # whose `build` types its call itself.
    type: Type
    passed_by: PassedBy
    # The argument a call that leaves the parameter out gets; None: required.
    default: Default | None
```

Every field is stated at each construction (no field defaults). Checked in
`__post_init__`: a parameter passed by position has no default.

- `Signature.parameters: tuple[Parameter[PrimitiveType], ...]`;
  `parameter_names` goes. `Signature.__post_init__` asserts names unique, and
  that every parameter is passed by position with no default (scalar
  signatures take positional arguments only until `struct`).
- Readers of a signature's types use `parameter.type`: `choose_signature`,
  `SignatureChoice.__post_init__`, `check_signatures` (duplicate detection
  compares the tuple of types), `FunctionNode.__post_init__`, the LQP
  visitor's slot roles (`parameter.name`), `ScalarAggregateFunction`,
  error/assert texts.
- `declarations.py`: `Parameter`, `NamedParameter` and `Scoping` go.
  `ListFunction.parameters: ClassVar[tuple[Parameter[None], ...]]` replaces
  `positional_parameters` + `named_parameters`. Positional parameters come
  before named ones (assert where checked, e.g. `__init_subclass__` or the
  binder).
- Scoping goes from the declaration: the builder's `argument` and
  `apply_argument` no longer assert a scoping. The function's own `build`
  decides which `Call` method it uses for each argument. The example shown
  when a struct is expected moves to the call site: `apply_argument(name,
  to, *, it=None, example: str)`; `GroupFunction` passes `"{status}"` and
  `"{n: count(it)}"`. Error text unchanged.
- `ScalarAggregateFunction.__post_init__` asserts each signature's parameter
  names equal those of the class's `parameters`.
- `default_catalog.py`: `_LEFT_RIGHT`/`_OPERAND` become helpers that build
  records, e.g. `_operands(INT, INT)` → `(Parameter("left", INT,
  PassedBy.POSITION, None), Parameter("right", …))`, `_operand(INT)`.
- `arguments.py`: `bind_arguments` reads `function.parameters`, split by
  `passed_by`. Same checks, same order, same texts.
- Tests: every `Signature(...)` construction in tests uses records (a small
  helper in the tests is fine if one already exists in that file's style).
  Tests that construct `Parameter`/`NamedParameter`/`Scoping` follow.
- Docs: `docs/implementation/*` and docstrings that name `parameter_names`,
  `positional_parameters`, `named_parameters`, `NamedParameter` or `Scoping`.

## Branch 2: `one-call`

One way to bind a call's arguments, one `Call` implementation, one builder
path for every call of a function, operators included.

- `Function` gains `parameter_lists() -> tuple[tuple[Parameter[object], ...], ...]`
  (name open): one list per signature for a `ScalarFunction` (`-` has a list
  of one and lists of two), the one `parameters` list for a `ListFunction`.
  Assert at declaration that two lists of one function that bind the same
  call bind it alike (same names and `passed_by` apart from types).
- One `bind_arguments(function, positional, named, span) -> BoundArguments`
  in `planner/arguments.py` replaces `bind_arguments` + `bind_scalar_arguments`.
  It records, per parameter name, the AST expression and whether the call
  gave it (False: a synthesized default). Error texts and their order stay
  exactly as today for both kinds of function, including
  `function 'x' takes 1 or 2 arguments, got 3`, `takes N positional
  argument(s)`, `has no parameter 'x'`, `duplicate argument 'x'`.
- `Call` (declarations.py): `positional_arguments()` goes; `arguments() ->
  tuple[Argument, ...]` gives every argument in parameter order, each built
  in the call's scope when first asked. `argument(name)`, `lift`, `cast`,
  `uses_default_argument`, `apply_argument`, `set_span`, `function_span`
  work for every function. A function asks for each argument at most once,
  by whichever method; the builder asserts every given argument was built.
- Builder: one module-level class implementing `Call` (holding the builder,
  the bound arguments, the scope, the span), and one method `_call(function,
  positional, named, span, scope)` that `_visit_binary_expr`,
  `_visit_unary_expr` and `_visit_call` all use. `_scalar_call`,
  `_ScalarCall`, `_Call` and the class match in `_visit_call` go. The
  operator arity check in `_operator` ("unknown operator '-'") stays where it
  is, since it is an operator's error.
- Spans: today `_scalar_call` does not run `_CallSpanVisitor` while
  `_visit_call` does. After the change both run it; check that no span
  changes (querydiff compares hover spans? if not, the playground snapshot
  does).
- `ScalarFunction.build` uses `call.arguments()`.

## Branch 3: `scalar-functions-any-arity`

`ScalarFunction.build` handles any number of arguments, one or more, in one
path (zero arguments wait for `struct()`, whose meaning is not settled).

- In each row of the enclosing context `K`, at most one argument is a list;
  every other argument is lifted to it. Two or more list arguments: the
  existing error, same text (`operator '+' cannot be applied between two
  lists; …`).
- The output's cardinality is the list argument's, else `K`; it is optional
  where any argument is.
- Casts before lifts, as today, so a lifted argument is converted once per
  row of the context.
- `_build_binary` and the 1-argument special case go. Error texts for a
  signature that does not fit stay as today (`unary '-' not supported for
  this type`, `operator '+' not supported for these types`).
- `ScalarOp`'s `check_signatures(…, {1, 2})` allows any number ≥ 1.
- The executor already applies a `FunctionNode`'s kernel to any number of
  arguments (`_pointwise(*argument_values)`); check its error and null
  propagation for three.
- Tests: a test catalog with a three-parameter scalar function (e.g.
  `clamp(x, lo, hi)`), covering pointwise application, lifting of the
  one-value-per-row arguments to the list one in any position, the
  two-lists error, implicit casts, optional and error propagation; elements
  of different sizes, an empty list included.
- Docs: where `docs/implementation/lifts.md`, `cardinality.md` or
  `docs/language/operators.md` state the rule for one or two operands of a
  scalar function, state it for any number, minimally.

## Branch 4: `function-node-call-signature`

A `FunctionNode` holds the signature as its call uses it, so that a later
variadic parameter is expanded once, at the call, and every reader of the
node still sees one parameter per argument.

- `CallSignature[Declarer, Apply]` in signatures.py: `declared:
  Signature[…]`, `parameters: tuple[Parameter[PrimitiveType], ...]` (one per
  argument, in argument order); `result`, `apply`, `declared_by` are the
  declared signature's (properties).
- `Signature.for_call(positional: int, named: tuple[str, ...]) ->
  CallSignature | None`: None where the call's arguments do not bind to the
  signature. Without variadic parameters, its parameters are the declared
  ones when the counts match.
- `choose_signature` filters by `for_call` instead of by arity, and
  `SignatureChoice.signature` is the `CallSignature`.
- `FunctionNode.signature: CallSignature[ScalarOp, ScalarApply]`; its
  `__post_init__` asserts `signature.declared` is one of the function's.
  The visitor, the plan text, the plan graph and the executor read it.
- `ScalarAggregateFunction.signature_for` reads the chosen call signature's
  `declared` where it needs the declared one.

Open for the reviewer: whether this branch is worth landing before the
variadic parameter exists, or belongs in the `struct` branch.

## Process

Each branch: a Sonnet subagent implements it in its own worktree; a Fable
subagent (medium) reviews the diff; iterate until a round finds nothing
substantive; push by explicit refspec; verify with `git ls-remote`. Commits
authored by the owner.

## Revisions after plan review round 1

- **Branch 4 is dropped.** Without a variadic parameter a call signature is
  an identity wrapper nothing can check, and `SignatureChoice` and
  `AggregateSignature` already record a per-call choice. The `struct` branch
  decides how the expanded parameters reach the node (extend `SignatureChoice`
  or a new record), with the binder's result feeding signature choice.
- **Branch 1:** with `Scoping` gone, docstrings that say "`VALUE` argument" /
  "`FUNCTION` argument" (declarations.py `Argument`, `Call`, `argument`,
  `apply_argument`, `function_span`; builder.py `_visit_call`) say instead
  "an argument built in the call's scope" (`call.argument`) and "an argument
  applied to each element of a list" (`call.apply_argument`). The function's
  `build` decides which.
- **Branch 2, binding rules stated:**
  - A parameter passed by position cannot be given by name: `count(operand:
    xs)` stays `function 'count' has no parameter 'operand'`. Add a test.
  - Count message: the counts are the sorted set of the numbers of positional
    parameters over the function's parameter lists. With one count and named
    parameters present: `takes N positional argument(s), got M`; otherwise
    `takes N argument(s)` / `takes 1 or 2 arguments, got M`; plural unless
    the only count is 1. Exactly today's texts for both kinds of function.
  - Only tests/planner/lqp/test_annotator.py reaches a scalar function by
    name; keep those tests green unchanged.
  - Spans: querydiff compares spans (hover, plan graph). `_CallSpanVisitor`
    on a scalar call should be a no-op; `built_before_call` copies all
    spanned nodes per call, which is quadratic per operator. Take the
    snapshot lazily or otherwise avoid the per-call copy; measure suite time
    before/after.
- **Branch 3 details:** signature errors stay before the two-lists error;
  the lift donor is the original list argument; `check_signatures` takes
  something that can say "one or more" (e.g. a minimum count, or a
  predicate) for scalar functions and exactly one for aggregates; the only
  doc to touch is docs/implementation/lifts.md:59-60. Make sure unary under
  nested contexts is covered (the "starts with K" assert now applies to it).
- **Kept (reviewer's low finding 5):** one `Parameter` record with the type,
  as the owner approved; constructions go through helpers so adding
  `variadic` later is one place per helper.
