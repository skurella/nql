# Design: how a call meets a function (binding, the `Call` API, node spans)

For the owner's review of #179. Nothing here changes the language: every
choice below is an implementation choice. Parts are marked **context**,
**recommendation** or **decision for the owner**.

## Summary

1. **Spans (recommendation, measured).** `_CallSpanVisitor`,
   `_argument_inputs` and #179's position counters exist for three nodes
   that `group` builds. Three `call.set_span` lines in
   `GroupFunction.build` replace all of it, with no span changing. This is
   independent of binding, can land first on `main`, and removes review
   comments 3 and 4.
2. **Binding (recommendation).** Choose first, by how the call is written,
   then look arguments up. The builder tries each of the function's
   signatures in turn and takes the first whose parameters take the call;
   only when none does, a separate function explains why. No
   `BoundArgument` record, no unions over a nested tuple on the main path.
   This is comment 5, with one limit: only the choice *by how the call is
   written* can come before the arguments are built; the choice *by type*
   needs them built, and stays in `ScalarFunction.build`.
3. **`Call` API (recommendation).** `Call.arguments()` goes;
   `ScalarFunction` asks for each argument by parameter name (comment 1),
   reading a new `Call.shape` to know which. The API does not shrink in
   #179 (one member replaces another); it shrinks at the top of the stack:
   `Argument.name` and two parameters of `choose_signature` go, and a
   variadic parameter is expanded in one place instead of two.
4. **List functions do not get `Signature` objects before generic
   signatures (recommendation).** `parameter_lists()` stays as one
   accessor, renamed `signatures_parameters()` as the owner suggested
   (comment 2). Alternative 2 below removes it altogether, at a cost.
5. A prototype of the recommendation at #179's level gives byte-identical
   outcomes to `origin/main` on 11,384 queries (Evidence, at the end).

A new term, used below: a call's **shape** is how it is written, the number
of arguments it gives by position and the names of those it gives by name.
The top of the stack already passes this pair around as `positional, named`
(`Signature.for_call`, `choose_signature`).

## 1. Spans: why the machinery exists, and what replaces it

**Context.** On `main`, after a list function's `build` returns,
`_CallSpanVisitor` walks down from the call's result and gives the call's
span to every node that has none. Three things follow:

- It cannot stop at "this node has a span": `group` gives its key reads the
  `by:` field's span, and behind them sits the read of the group node's
  `key`, which has none. So it stops at nodes that had a span *before the
  call*, which needs a snapshot: `self._spans.nodes()`, a copy of every
  spanned node, per call.
- While `into:` is applied, `group`'s own nodes (`to`, `it`) have no span
  yet. A call nested in `into:`, such as `count(it)`, would walk into them
  and stamp its own span; `_argument_inputs` remembers them to skip them.
- #179 sends operators through the same path, so the per-call copy became
  quadratic; `_NodeSpans.count()/position()` and `_argument_input_position`
  replace the copy with counters.

**Finding.** A call's result needs none of this: `visit` records it with
the call's span (`_record`). What else the visitor ever spans, across the
corpus and 5,500 generated queries (8,389 plans), on `main` and on #179:
only `group`'s `GroupByNode`, the read of its `key`, and the read of its
`value` when `into:` is left out. The top of the stack adds one: the
`FunctionNode` of a zero-argument `struct()`, which is lifted to the
context, so the lift is the result.

**Recommendation.** The contract becomes: *a function gives a span to every
node it builds other than its result* (`call.set_span`, `call.cast`,
`call.lift`, `call.apply_argument` already do). `GroupFunction.build` gains
`call.set_span(group_lqp, call.span)`, the same for `group_key_lqp`, and
for `group_value_lqp` in the branch where `into:` is left out.

Deleted: `_CallSpanVisitor`, `Builder._argument_inputs`,
`_argument_input_position`, `_NodeSpans.nodes()/count()/position()`,
`_BuilderCall.argument_lqps`, the `built_before_call` closure. A forgotten
span is caught by `check_every_node_has_a_span_in_the_query`
(`tests/plan_checks.py`), which already runs on every corpus plan. With the
three lines and the visitor disabled, every node's span in all 8,389 plans
is the same as today.

## 2. Binding: what constrains any design

**Context.** Two facts shape every alternative.

- *Two choices, at two times.* Whether a call can be written this way
  (count, names) is checked before any argument is built; today's error
  order depends on it (`count(courses, nope)` reports the count, not
  `nope`). Which signature fits the argument *types* can only be chosen
  after the arguments are built, and only the function can build them: each
  function's `build` decides how an argument is evaluated (settled). So
  "choose the signature first, then bind" holds for the first choice only.
- *What a scalar function's signatures share.* All signatures of `-` with
  two positional parameters name them `left`, `right` (#179 asserts this,
  `_bound_alike`). So after the first choice the call's parameter *names*
  are known, though not their types. Binding needs only names.

What is wrong in #179's `bind_arguments`, concretely: it computes unions
over all lists up front, picks one list as a stand-in, and stores that
list's `Parameter` in each `BoundArgument`, so `1.5 - 2` is recorded as
bound to `left: int`. At the top of the stack it also expands a variadic
parameter, which `Signature.for_call` then expands again.

## 3. Alternatives

### Alternative 1 (recommended): the builder picks the parameters by the call's shape; the `Call` looks arguments up

Needs: `CallShape(positional: int, names: tuple[str, ...])` and
`takes(parameters, shape) -> bool` in `signatures.py`;
`Function.signatures_parameters()` (the rename); in `planner/arguments.py`
`call_parameters`, `_no_signature_takes`, the duplicate-name check and
`default_argument`; `Call.shape`. Gone: `BoundArgument`, `Call.arguments()`.

```python
# planner/arguments.py
def call_parameters(function, named, shape, span) -> tuple[Parameter[object], ...]:
    _check_unique_named_arguments(named)                 # duplicate argument 'x'
    for parameters in function.signatures_parameters():  # each signature in turn
        if takes(parameters, shape):
            return parameters
    raise _no_signature_takes(function, named, shape, span)

# signatures.py
def takes(parameters, shape) -> bool:
    if positional_count(parameters) != shape.positional:
        return False
    by_name = {p.name for p in parameters if p.passed_by is PassedBy.NAME}
    return by_name.issuperset(shape.names)
```

`_no_signature_takes` runs only on the error path and is the one place that
looks at all signatures together: a name none has (`has no parameter 'x'`),
else the counts (`takes 1 or 2 arguments, got 3`).

```python
# builder.py
def _call(self, function, positional, named, span, scope):
    shape = CallShape(len(positional), tuple(argument.name for argument in named))
    parameters = call_parameters(function, named, shape, span)
    call = self._BuilderCall(self, shape, parameters, positional, named, scope, span)
    result = function.build(call)
    assert all(id(e) in self._built for e in (*positional, *(a.expr for a in named)))
    return result

# _BuilderCall.__init__: the argument the call writes for each parameter
by_position = [p.name for p in parameters if p.passed_by is PassedBy.POSITION]
self._written = {**dict(zip(by_position, positional, strict=True)),
                 **{argument.name: argument.expr for argument in named}}

def uses_default_argument(self, name): return name not in self._written
def argument(self, name):
    expression = self._written[name]
    return Argument(self._builder.visit(expression, self._scope), expression.span)
# apply_argument: the struct is self._written[name], or, left out,
# default_argument(parameter.default, self._span), made where it is used.

# ScalarFunction.build: choose by shape, ask one by one, then choose by type
candidates = tuple(s for s in self.signatures if takes(s.parameters, call.shape))
arguments = tuple(call.argument(p.name) for p in candidates[0].parameters)
kinds = tuple(element_kind(a.lqp.output_type) for a in arguments)
match choose_signature(candidates, kinds, call.type_catalog): ...   # as today
```

`GroupFunction.build` is `main`'s plus the three `set_span` lines:
`call.argument("input")`, `call.apply_argument("by", to=input_lqp)`,
`call.uses_default_argument("into")`. Two small deletions fall out. The
default `{value: it}` AST for `into:` is never built today ("built for
binding only"); made where it is applied, it is never made. The error
`function 'f' needs argument 'x'` is unreachable (every parameter passed by
name must have a default) and goes.

At the top of the stack, `takes` grows into the one place a variadic
parameter is expanded, generic over the parameter's type:

```python
def parameters_for_call[Type](parameters, shape) -> tuple[Parameter[Type], ...] | None
```

`Signature.for_call(shape)` wraps its result in a `CallSignature`; the
builder uses it untyped for the same check. `ScalarFunction.build` becomes
`candidates = tuple(c for s in self.signatures if (c := s.for_call(call.shape)) is not None)`.
`Argument.name`, the `positional`/`named` parameters of `choose_signature`
and the expansion in `bind_arguments` go. `_no_signature_takes` gains
`parameter 'item' of function 'list' is passed by position` as its first
check. Error texts: unchanged, in the same order (duplicate, unknown name,
count); measured on the prototype.

### Alternative 2: the function binds; `Function` is only `build`

The builder checks duplicate names and calls `function.build(call)`.
`Function` exposes no parameters. `Call` gains
`bind(*signatures_parameters) -> tuple[Parameter[object], ...]`, which does
what `call_parameters` does, and every `build` starts with it:

```python
# ScalarFunction.build
parameters = call.bind(*(s.parameters for s in self.signatures))
arguments = tuple(call.argument(p.name) for p in parameters)
# GroupFunction.build
call.bind(self.parameters)
input_lqp = call.argument("input").lqp
```

Gain: no accessor on `Function` (comment 2 in full), a four-line builder
path, and it reads literally as "choose, then bind". Cost: `Call` has two
states (before and after `bind`); five `build` methods must each bind
first, and one that forgets reports an assertion, not the user's error;
reporting a wrongly written call before any argument's error becomes each
function's duty. Error texts: the same, if every `build` keeps the order.

### Alternative 3: every function declares `Signature`s now, a list function one untyped signature

The builder path is Alternative 1's with `function.signatures` and
`signature.takes(shape)`. It needs, before generics: a `Signature` a list
function can construct, either with `result=None` and `apply=None` beside
the `None` parameter types, or a new base class holding only parameters;
and a rename of `ScalarAggregateFunction.signatures`, which already exists
with another meaning (one parameter `operand`, typed by the *element* of
the folded list), since every `AggregateFunction` would then have both.
The `build` sketches are Alternative 1's. Error texts: as Alternative 1.

Gain: "rely on Signatures" literally, today. Cost: one placeholder class
and one rename, both of which generic signatures replace
(`sum(list(int)) -> int` merges an aggregate's two declarations and gives
results real types). Alternative 1 reaches the same builder code now; when
generic signatures land, `signatures_parameters()` is replaced by
`function.signatures` in the two functions that read it.

## 4. Recommendation

**Recommendation:** the span change of section 1, then Alternative 1.

- It answers each review comment: 1 (`arguments()` gone, one by one), 2
  (renamed; removal waits for generic signatures, or take Alternative 2), 3
  and 4 (deleted), 5 (each signature in turn, chosen before anything is
  looked up; no record per bound argument).
- It deletes more than it adds. Prototype at #179's level: `builder.py` 884
  lines (`main` 968, #179 943), `arguments.py` 81 (`main` 99, #179 112).
- At the top of the stack: one variadic expansion, no `Argument.name`, a
  simpler `choose_signature`.
- It keeps one invariant #179 already asserts: signatures of one function
  with as many positional parameters name them alike. That is what makes
  `candidates[0].parameters` a fair source of names.

Why not Alternative 2: the check that a call is written correctly is the
same for every function and reads declared data, so it belongs in one
place, before `build`. Why not Alternative 3: it adds temporary structure
that generic signatures delete.

## 5. Restructuring the stack

Current stack on `main`: `one-call` (#179) → `scalar-functions-any-arity`
→ `function-arguments-in-parentheses` → `list-type-function` →
`no-argument-named-it` → `variadic-parameters` → `struct-type-function`.

| Branch | What happens |
|---|---|
| new, on `origin/main`: "A function spans the nodes it builds" | Section 1. A refactor with no output change; about 40 lines deleted. |
| `one-call` (#179) | Rebased on it, kept as the same PR with new commits per review comment: Alternative 1. Its span changes disappear; `bind_arguments` → `call_parameters`; `Call.arguments()` → `Call.shape`; rename. `AGENTS.md`'s line on `planner/arguments.py` is updated in the same PR. |
| `scalar-functions-any-arity` | Rebase. One conflict: the first lines of `ScalarFunction.build`. |
| `function-arguments-in-parentheses` | Two lines in `lqp/format.py` plus snapshots; does not depend on #179. Can move to `main` directly. |
| `list-type-function` | Rebase. Its "passed by position" check moves into `_no_signature_takes`. |
| `no-argument-named-it` | One line in the parser; does not depend on #179. Can move to `main` directly. |
| `variadic-parameters` | Redone, smaller: `parameters_for_call` as the one expansion, no binder growth, no `Argument.name`, `choose_signature(candidates, …)`, one `set_span` for the zero-argument node. Worth a fresh review. |
| `struct-type-function` | Rebase (catalog and `values.py` only). |

Nothing needs folding. The two moves shorten the stack from seven
branches to five and are optional.

## 6. Decisions for the owner

1. The span contract: a function spans every node it builds other than its
   result, replacing "a node left without a span shows the call's". No span
   changes, so the plan's display is untouched.
2. Alternative 1, 2 or 3 for binding.
3. With Alternative 1: the accessor's name (`signatures_parameters`, as you
   suggested, or another), and the names `CallShape` / `Call.shape`.
4. `Call.arguments()` replaced by `Call.shape`, `ScalarFunction` asking one
   by one in the order of the first candidate's parameters. Otherwise keep
   `arguments()` in #179; `variadic-parameters` then adds `shape`.
5. Removing the unreachable error `function 'f' needs argument 'x'`.
6. Whether the span refactor is its own PR before #179 ("refactors go
   first" suggests so), and whether `function-arguments-in-parentheses` and
   `no-argument-named-it` move onto `main`. `decisions.md` says branches
   only until you ask for PRs.

## Evidence

Run in scratch copies under
`/tmp/claude-0/-home-user-nql/e36465d8-d410-5e09-9561-0da837531fd0/scratchpad/exp/`;
no tracked file was changed.

- `spans.py`, `spans2.py`: visitor disabled plus the three `set_span`
  lines; 0 of 8,389 plans differ in any node's span, on `origin/main` and
  on #179. At the top of the stack 16 of 8,605 differ, all the
  zero-argument `struct()` node.
- `proto179/`: the span change and Alternative 1 at #179's level
  (`nql/planner/arguments.py`, `nql/planner/lqp/builder.py`,
  `nql/functions/declarations.py`, `nql/functions/signatures.py`).
  `tools/querydiff.py run` on 11,384 queries (corpus, 6,000 generated,
  2,500 numeric, seed 5) writes a file byte-identical to `origin/main`'s:
  type, plan text, hover spans, plan graph with node spans, value,
  formatted error (9,191 ok, 1,804 errors, 389 parse errors).
- Its tests: 2,337 pass, all 1,768 snapshots among them. Three unit tests
  fail: they call `choose_signature` with signatures of mixed parameter
  counts, a filter the prototype moved to the caller. Keeping the filter
  inside `choose_signature` in #179 avoids touching them.
- Not prototyped: the top of the stack under Alternative 1; its sketch is
  reasoned from `variadic-parameters`' code, not run.
