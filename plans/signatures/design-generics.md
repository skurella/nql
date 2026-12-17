# Generic signatures: design

Status: draft, revised after review round 5. Branch `generic-signatures-design`, on `main` at
`54fecf4` (#182).

## 1. Goal

Every function declares its parameters with types, and the LQP builder types every call from its
declarations. A declared type may hold a **type variable** (`T`). A call's types come from matching
the arguments' types against the declared ones, which gives a **substitution** for the variables,
and from applying that substitution to the declared result.

The targets named by the owner:

- `count(list(T)) -> int` and `single(list(T)) -> T`, in place of the hand-typed
  `CountFunction.signature_for` and `SingleFunction.signature_for`.
- One declaration per aggregate: `sum(list(int)) -> int` and `sum(list(float)) -> float`, in place
  of element-typed `Signature`s plus a separate untyped `parameters`.
- List functions' parameters get types (`Parameter[None]` stays only for), all but `group`'s `by:` and
  `into:` (owner decision: they need types for an argument applied to each element).
- `Function.signatures_parameters()` goes (4.6 says what replaces it; 4.5 why it cannot be
  `function.signatures` for every function).

## 2. Terms

Each is defined once, in terms of the repo's existing ones.

- **Hand-typed function**: a function whose `build` computes its call's types itself instead of
  reading them from declarations. On `main`: `count`, `single`, `group`, `flatten`, `has_value`.
- **Kernel function**: a function the executor applies through a declared implementation
  (`apply`): the scalar functions and the aggregates. `group`, `flatten` and `has_value` are not:
  each builds its own node.
- **Type variable**: a name, `T`, standing for one whole type (`NqlType`: a primitive, struct or
  list, optional or not) that each call decides.
- **Type pattern**: a declared parameter or result type, written like a type of the language
  (`int`, `list(int)`, `int?`) but which may hold type variables (`list(T)`) and holds no
  alignments.
- **Match**: an argument's type matches a type pattern when the pattern's variables can be replaced
  by types that make the two the same, apart from alignments and the implicit conversions of 4.3.
- **Substitution**: what a match gives: a type for each variable. Applying it to a pattern replaces
  each variable by its type. (Not *binding* an argument to a parameter, `planner/arguments.py`.)
- **Call signature**: a kernel function's declared signature as one call uses it: whole types
  (`NqlType`) for each parameter and the result, and the implementation.

## 3. What `main` has today (context)

| Where | What it does | Why it exists |
| --- | --- | --- |
| `Signature.parameters: tuple[Parameter[PrimitiveType], ...]`, `result: PrimitiveType` (`functions/signatures.py`) | A scalar function's or aggregate's parameter and result as element kinds | Signatures cannot say a list or a variable |
| `ScalarAggregateFunction` (`functions/declarations.py`) | Declares `sum`'s `(operand: int)` and `(operand: float)` for *one element*, then checks by hand that the element is not a list and not optional | Same |
| `ListFunction.parameters = (positional_parameter("operand"),)` | A second, untyped declaration of the aggregate's parameter, `Parameter[None]` | Binding needs parameters every function has |
| `CountFunction.signature_for`, `SingleFunction.signature_for` | Type a call by hand: `count` takes any element, `single` gives its element | No `T` |
| `AggregateSignature` (`functions/kernels.py`) | What an `AggregateNode` holds: whole types for element and result, `apply`, `declared_by` | A call signature under another name |
| `Function.signatures_parameters()`, read by `planner/arguments.py` and `Builder._operator` | Maps a number of positional arguments to untyped parameters | Two declaration forms |
| `GroupFunction`, `FlattenFunction`, `HasValueFunction` | Untyped `parameters`; `build` checks the input by hand | No types for list functions |

What calls give on `main` (university and optional catalogs; `marks: list(int?)`,
`zs: list(int)?`, `nested: list(list(int)?)`, `mark: int?`, `flag: bool?`):

| Query | Result on `main` |
| --- | --- |
| `count(courses.lectures)` | `3` : `int` |
| `sum(students.cohort)` | `6071` : `int` |
| `avg(students.cohort)` | `2023.6666666666667` : `float?` (cohorts cast to float) |
| `count(marks)` | `3` : `int` |
| `single(marks)` | type `int?` |
| `count(zs)` | unsupported: aggregate 'count' of an optional list is not supported yet |
| `1 + mark` | `int?` |
| `flag or true` | `true` : `bool?` |
| `has_value(marks)` | `[true, false, true]` : `list(bool)` |
| `flatten(nested)` | `[1, 2]` : `list(int)` |

## 4. The design, component by component

### 4.1 What a pattern is matched against (implementation)

Every call is evaluated once per row of the enclosing context `K`. What a declared parameter type is
matched against depends on the kind of function. No query's meaning changes: this is how the
declarations are read.

- **A scalar function's parameter** is matched against one element as the function applies to it.
  As on `main`, a pattern is matched against the element's primitive (`element_kind`: every list
  and `?` on the way removed), and then the rules for optional operands and lists in
  `docs/language/operators.md` apply unchanged (pointwise application through the one argument with
  lists past `K`, the others lifted to it; a null operand gives null). So a declared `int` reads two ways: in a scalar function it takes `int?` and lists through these
  rules, in an aggregate's `list(int)` neither (decision 3; it is `main`'s behaviour). So `1 + students.cohort` matches `+(left: int, right:
  int) -> int` per cohort, and `mark = 2.5` matches `=(left: float, right: float)` with `mark`
  converted; whether the result is optional is decided by those rules, as today.
- **A list function's parameter** is matched against the argument per row of `K`: the part of its
  type past `K`'s axes. `count(list(T))` says that per row of `K` `count` takes a list, and `T` is
  its element type, as `AggregateFunction.build`'s docstring says ("an aggregate folds the first axis of its operand past
  `K`"). An optional list there does not match a list pattern (4.3 rule 1); `main` reports it as
  "not supported yet", and the refactors keep that (4.7). `docs/language/aggregates.md` and
  `flatten.md` plan "a null list gives null"; that feature will remove the `?` before matching and
  add it to the result.

### 4.2 `TypePattern` (implementation)

**Purpose.** A declared parameter or result type: a type without alignments that may hold type
variables.

**Where.** `functions/patterns.py` (new; `signatures.py` imports it).

**What it holds.**

```python
@dataclass(frozen=True)
class PrimitivePattern:
    """A primitive type, `int` or `int?`."""
    primitive: PrimitiveType
    optional: bool = field(kw_only=True)


@dataclass(frozen=True)
class ListPattern:
    """`list(item)`. No `?`: no declaration needs `list(item)?`."""
    item: TypePattern


@dataclass(frozen=True)
class TypeVariable:
    """`T`: stands for one whole type that each call decides, `?` included.
    A variable in a result appears in a parameter (asserted)."""
    name: str


type TypePattern = PrimitivePattern | ListPattern | TypeVariable
```

- **Where `?` may appear.** Only on a primitive in a result: `min(list(int)) -> int?`. `T?` in a
  result (the docs write `min, max | T | T?`, `aggregates.md:74`) is deferred with decision 4. A parameter's pattern holds
  no `?` (asserted where a signature is declared): no function needs one, and a `?` in a parameter
  needs a rule of its own (Kotlin, Swift and C# let a `T?` parameter take a `T` as well), decided
  when a function needs it.
- **No struct pattern.** No function needs one now; `group` checks that its input's elements are
  structs itself (4.5).
- **Who creates it.** Declarations in `functions/default_catalog.py`, through `PrimitivePattern`,
  `ListPattern` and `TypeVariable` directly or small local helpers named for what they declare
  (`_operand`, as today). **Who reads it.** `match` (4.3), and the error messages (4.7).
- **Relation to `NqlType` and `TypeValue`** (decision 4). `NqlType` holds alignments; `TypeValue`
  (with `ListKind`, #182) is a type as a value, without alignments, and its text is how the
  language writes a type (`list(int?)?`). A pattern is a type without alignments plus variables.
  - *Separate `TypePattern` (recommended).* A value never holds a variable, so `TypeValue` and the
    executor never meet one; a declaration never needs to be a value. Cost: a third type
    representation, and the later error texts need a printer for it (`TypeValue`'s text is the
    precedent).
  - *`TypeValue` with a variable kind.* One representation of "a type without alignments" and one
    printer. Cost: every reader of a `TypeValue` (the `list` and `?` type functions, `==` on types,
    the executor) must handle or rule out a variable, which no query can produce.

### 4.3 Matching (implementation)

```python
def match(
    patterns: tuple[TypePattern, ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
) -> Match | None:
    """How `arguments` match `patterns`, or None where they do not."""


@dataclass(frozen=True)
class Match:
    substitution: Mapping[TypeVariable, NqlType]
    # Per argument, the implicit conversion it needs, or None.
    conversions: tuple[Conversion | None, ...]
```

The rules, applied to what 4.1 matches:

1. **Structure agrees exactly, apart from alignments.** A list pattern meets a list that is not
   optional; a primitive pattern meets the same primitive, not optional, so `avg(marks)` does not
   match `avg(list(float))`.
2. **A variable takes the whole type it meets**, its `?` and alignments included: `single(marks)`
   gives `T = int?`, so the result is `int?`, as on `main`; `count(courses.lectures)` gives
   `T = list({week: int, title: text})`.
3. **A variable appears in one parameter**, asserted where a signature is declared. How several
   arguments decide one variable is a language decision none of this work needs; it comes with the
   first function that has one (sort's `=(T, T)`, section 7). This defers the owner's question
   "how `T` is bound when argument types differ" (decision 5).
4. **An implicit conversion applies to an element primitive.** Where the pattern has a primitive
   and the argument a different primitive at the same place, the argument matches if the type
   catalog declares an implicit conversion between them (`int` to `float`); both are not optional
   (rule 1). This covers both
   conversions on `main`: a scalar function's operand (`1 + 2.5`) and an aggregate's elements
   (`avg` of ints). The builder casts the argument as today; a `CastNode` casts every element of a
   list. A variable never converts.

**Applying the substitution to a result** replaces each variable by its type, alignments included.
No result in this work writes a list itself, so no alignment is minted there; the first function
that does (`sort`'s `list(T) -> list(T)`) decides how. `AggregateFunction.build` still mints fresh
alignments for the result's first lists (`with_fresh_first_lists`), as today.

**Ranking.** `choose_signature` keeps its rule: of the signatures that match, the one needing the
fewest conversions; a tie is an error. A function does not declare both a signature with a
variable and one without for the same number of parameters (asserted), so no tie between them can
arise; section 7 lists the ranking rule as a question for the first function that needs it.
`choose_signature` is the one entry point from a function's signatures, the argument types (4.1)
and the type catalog to a call signature: it returns a `SignatureChoice` (the call signature and
the conversions) or `NoSignature`. Tests that build nodes by hand go through it, as they go through
`signature_for` today.

### 4.4 `Signature` and `CallSignature` (implementation)

```python
@dataclass(frozen=True)
class Signature[Declarer, Apply]:
    """A kernel function declared for one list of parameter types."""
    parameters: tuple[Parameter[TypePattern], ...]   # was Parameter[PrimitiveType]
    result: TypePattern                              # was PrimitiveType
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)


@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it: per parameter, the
    argument's type that its pattern matched (4.1), after any conversion,
    with the argument's alignments; the result pattern with the
    substitution applied. Null propagation is not in it: it is in the
    node's output type."""
    declared: Signature[Declarer, Apply]
    parameters: tuple[Parameter[NqlType], ...]
    result: NqlType
    # The declared signature's, unless the call wraps it (variadic
    # parameters pass named arguments as keywords).
    apply: Apply

    @property
    def declared_by(self) -> Declarer:
        return self.declared.declared_by
```

- **One meaning for both nodes.** The parameters are always what the patterns matched, the result
  always the declared result with the substitution applied. A scalar
  function's patterns are primitives, so its parameters and result are non-optional primitives:
  `1 + mark` holds result `int`, and the node's output is `int?` by null propagation. An
  aggregate's are what its patterns say: `avg` holds parameter `list(float)` and result `float?`,
  since `avg` declares `-> float?`.
- **Node invariants.** `FunctionNode` checks, as today, that `declared` is one of its function's
  signatures, that each parameter's type is its argument's element kind, and that the result's kind
  is its output's element kind. `AggregateNode` checks that `parameters[0]`'s type is its operand
  per row of `K` apart from alignments, and that its output per row of `K` is `result` apart from
  the fresh first lists, as it checks `element` and `result` today. Holding `declared` lets a node
  re-check with `match` later; `main`'s "not re-checked" comment stays true for now.
- It is `AggregateSignature` generalised (`element` becomes `parameters[0]`'s type, the whole list
  per row of `K`), the scalar functions' `ScalarSignature` the sort work plans, and the variadic
  branch's `CallSignature`, which already holds `declared` and its own `apply`.
- For `and` and `or`, whose kernel takes null elements (`takes_null_and_error_elements`), the
  parameters say `bool` though the kernel may get `null`; that flag says so, as today.

### 4.5 Declarations under the design

Kernel functions declare `signatures`. One aggregate in full:

```python
INT_ = PrimitivePattern(INT, optional=False)
FLOAT_ = PrimitivePattern(FLOAT, optional=False)


def _operand(pattern: TypePattern) -> tuple[Parameter[TypePattern], ...]:
    """The parameter of a unary operator or of an aggregate."""
    return (
        Parameter(name="operand", type=pattern, passed_by=PassedBy.POSITION, default=None, example=None),
    )


"sum": AggregateFunction(
    "sum",
    signatures=(
        Signature(_operand(ListPattern(INT_)), INT_, _typed_fold(int, _sum_from(0))),
        Signature(_operand(ListPattern(FLOAT_)), FLOAT_, _typed_fold(float, _sum_from(0.0))),
    ),
    takes_error_elements=False,
),
```

The rest, in the docs' notation:

| Function | Declaration |
| --- | --- |
| `count` | `count(operand: list(T)) -> int` |
| `single` | `single(operand: list(T)) -> T` |
| `sum` | `sum(operand: list(int)) -> int`, `sum(operand: list(float)) -> float` |
| `min`, `max` | `(operand: list(int)) -> int?`, `(operand: list(float)) -> float?` |
| `avg` | `avg(operand: list(float)) -> float?` |
| `any`, `all` | `(operand: list(bool)) -> bool` |
| scalar functions | as today, each type a primitive pattern: `+(left: int, right: int) -> int`, … |
| `has_value` | parameters only: `(operand: T)` (decision 1) |
| `flatten` | parameters only: `(input: list(T))` (`list(list(T))` would reject `flatten(nested)`) |
| `group` | parameters only: `(input: list(T), by:, into:)`, `by:` and `into:` untyped |

What goes: `CountFunction`, `SingleFunction`, `ScalarAggregateFunction` (one `AggregateFunction`
with `signatures`), `optional_result` (the result pattern says `?`), `Aggregate.signature_for`,
`AggregateSignature`, `positional_parameter`, `signatures_parameters()`.

**`group`, `flatten`, `has_value` (decision 1 for the owner).** They have no result a pattern can
describe and no `apply`:

- `group`'s result is built from its `by:` and `into:` structs; it needs its input's elements to be
  structs.
- `flatten` concatenates *every* list level past `K` (`docs/language/flatten.md`):
  `flatten(degrees.years.modules)` is every module, and no pattern says "every level".
- `has_value` resolves the outermost `?` going inward from `K` (#185): `has_value(marks)` is one
  bool per mark, and `has_value(mark)` is one bool.

Their `build`'s checks are stricter than any pattern here (`list(T)` matches `flatten(students)`,
`group(courses.lectures.week)` and `group(courses.lectures, by: {week})`, which `main` rejects;
`T` matches anything), so those checks stay as they are and still decide. Plainly: nothing reads
these three functions' types except an assert that every call they accept matches them. The types
document the functions and keep the declaration from drifting from `build`; binding reads only
names, `passed_by`, `default` and `example`.

How they are declared (decision 1):

- *Parameters only (recommended).* `group`, `flatten`, `has_value` declare one typed parameter
  list; kernel functions declare `signatures`. What binding reads is `parameter_lists` (4.6). Cost:
  your target "`signatures_parameters()` becomes `function.signatures`" holds for kernel functions
  only.
- *A parameters-only base that `Signature` extends.* `ParameterList(parameters)`, and
  `Signature(ParameterList)` adds `result` and `apply`; every function has
  `signatures: tuple[ParameterList, ...]`, kernel functions' all `Signature`s. Keeps
  `function.signatures` for all. Cost: readers that need a result or `apply` narrow with `match` on
  the class.
- *A `Signature` with `result=None` and `apply=None`*, which `design-call-binding.md` (Alternative
  3) rejected as temporary; for these three it would be permanent. Not recommended.

### 4.6 What replaces `signatures_parameters()` (implementation)

Every `Function` has `parameter_lists: tuple[tuple[Parameter[TypePattern | None], ...], ...]`: a
kernel function's are its signatures' parameters, the others declare one list. (`None` is only
`group`'s `by:` and `into:`.) Under decision 1's second option this is `function.signatures`.

- `call_parameters` (`planner/arguments.py`) returns the **candidate lists**: those with as many
  parameters passed by position as the call gives. Lists with the same number of parameters name
  them alike and agree on `passed_by`, `default` and `example` (asserted, moved from
  `ScalarFunction.__post_init__` to `Function`); only their types differ (`sum`, `-`). `Call` reads
  names, `passed_by`, `default` and `example` from them, which agree across candidates.
  `Call.parameters` becomes `Call.parameter_names: tuple[str, ...]`, which is all
  `ScalarFunction.build` reads (it asks for each argument by name); the candidates' types are read
  only by `choose_signature`.
- `Builder._operator` checks the same lists. The variadic-parameters work later expands a list per
  call here.

### 4.7 Errors when no declaration matches

**In this work (implementation; decision 2): `main`'s texts and error kinds stay.** For an
aggregate, on a mismatch the function runs `main`'s hand checks, in `main`'s order, to say why
(the *diagnosis*); they no longer decide whether a call is accepted, and a diagnosis that finds no
reason is an assertion failure. Scalar functions have no such checks: a mismatch gives today's
"not supported" message. For `group`, `flatten`, `has_value` the checks
stay as they are (4.5). So every refactor keeps every message and whether it is an annotation error or
"not supported yet", which `querydiff` checks. Examples it must keep: `sum(courses.lectures.title)`
"not supported for this type" but `sum(courses.lectures.week)` "flatten first"; `any(marks)` and
`sum(marks)` differ; `sum(mark)` "nothing to fold"; `count(zs)` "not supported yet";
`group(department)` "group requires a struct"; `group({x: 1}, by: {x})` its singleton message;
`group(opt_rows)` "not supported yet"; `flatten(department)` "nothing to flatten".

**Later, separately (language: the texts).** Those checks duplicate `match` until messages are
derived from the mismatch, for example `function 'sum' takes list(int) or list(float), got
list(text)`, and the checks are deleted. That proposal is its own decision and PR, with the full
before/after table, and needs: a form for several parameters (`flag = 1`) and for a scalar
function, whose "got" is an element (`list(1)` would read "takes type, got int"); a printer of
types in the language's syntax, including structs (hover writes `{name: text}`, the docs
`struct(name: text)`, and `sum(courses)` would print about 150 characters); and whether the hints
(`flatten first`, `not optional`, `nothing to fold beneath the enclosing context`) go. It also makes
visible that `int` in `+(int, int)` takes `int?` and lists while in `sum(list(int))` it takes
neither (4.1).

**Cost of keeping the texts until then.** Telling `main`'s aggregate messages apart needs `main`'s
element-kind choice, which looks inside the list pattern, ignores lists and `?`, and asks whether
any signature takes the element's primitive: the body of today's
`ScalarAggregateFunction.signature_for`, about 30 lines, kept as the diagnosis beside `match`. It is
deleted only when the derived texts land. The alternative is to derive the texts in PR 1, making it
a behaviour change rather than a refactor.

## 5. How languages in common use do it (context)

- **Rust, TypeScript, Swift, Haskell**: generic functions; a call's types come from unifying
  argument types with parameter types. NQL needs only one-way matching, since the arguments' types
  are known.
- **PostgreSQL**: polymorphic pseudo-types `anyelement` and `anyarray`; an overloaded function is
  chosen by fewest casts, as `choose_signature` does. Its error: `function sum(text) does not
  exist`, with a hint.
- **DuckDB**: functions declared over templated types (`list_extract(LIST(T), BIGINT) -> T`); an
  error lists the candidate signatures, as the later proposal in 4.7 would.
- **C#**: lifted operators: `int + int` applied to an `int?` gives `int?` without a declaration,
  the rule 4.1 applies before matching a scalar function.

## 6. Relation to other work (context)

- **Variadic parameters** (to be redone on `main` by the parent session): its call signature, with
  a variadic parameter expanded per argument, is the record of 4.4.
- **sort's refactor** plans `ScalarOp.signature_for` returning a `ScalarSignature` with
  `Parameter[NqlType]`: the record of 4.4, and the hand-typing that PR 1 removes from aggregates.
  Which lands first is the orchestrator's to propose to the owner (AGENTS.md: features wait for the
  refactor that reshapes them).
- Three efforts need `CallSignature`. Under the recommended split it lands alone in PR 1 (section
  8), and variadic parameters and sort build on it. This reverses the order recorded earlier
  (variadic parameters first): the parent session agrees to redo variadic parameters on it.

## 7. For the first function with a variable in several parameters (not this work)

Sort's `=(T, T)` on structs will need, as language decisions: how the arguments decide `T` (the
list literal's `common_type` unifies `?` but mints fresh alignments and does not convert, so
`[1, 2.5]` is an error while `1 = 2.5` and `mark ?? 2.5` convert); and how a signature with a
variable ranks against a concrete one (`1 = 2` matches both `=(int, int)` and `=(T, T)` with no
conversion). Constraints such as "`T` has an order" (Rust's trait bounds, Haskell's `Ord a =>`,
Swift's `T: Comparable`) and "`T` is a struct" for `group` come then too.

## 8. PR split (decision 6)

**Groundwork first (recommended).**

1. **Refactor: a call signature for scalar functions.** `CallSignature` (4.4) held by
   `FunctionNode`; `Signature`'s types stay primitives (a primitive is the only pattern yet). Small;
   it is all variadic parameters and sort need, so they can start after it.
2. **Refactor: kernel functions declared by type patterns.** `TypePattern`, `match`; `Signature`
   over patterns; `AggregateNode` holds a `CallSignature`; one `AggregateFunction`; `count` and
   `single` declare `list(T)`; `AggregateSignature`, `CountFunction`, `SingleFunction`,
   `ScalarAggregateFunction`, `signature_for` go. `main`'s hand checks become the diagnosis (4.7).
3. **Refactor: typed parameters for every function.** Decision 1's form; `group`, `flatten`,
   `has_value` declare typed parameters, their checks unchanged, plus the assert;
   `signatures_parameters()` and `positional_parameter` go; binding returns the candidate lists.

**Alternative: two PRs.** 1 and 2 above as one PR. Fewer intermediate states (`FunctionNode` and
`AggregateNode` change together), but variadic parameters and sort wait for the larger PR.

Later: the derived error texts (4.7), a behaviour change of its own.

Each refactor compares the playground's outputs (plan text, plan graph, hover types, results,
errors) on `origin/main` and the branch for every query in `python/tests` and the web examples, and
runs generated queries on `origin/main` and the branch, since both PRs replace accept/reject
logic: `tools/querydiff.py compare origin/main`, plus a grid of every list function over every
catalog path and form on all three catalogs (`querydiff` generates no `flatten` or `has_value` and
nothing on the optional catalog; a review round ran such a grid, about 28,000 queries, against a
model of the matching).

## 9. Decisions for the owner

1. **(implementation)** How `group`, `flatten`, `has_value` are declared (4.5): parameters only
   (recommended; then `parameter_lists` is `signatures_parameters()` renamed and typed, and your
   target "`function.signatures`" holds for kernel functions only), or a parameters-only base that
   `Signature` extends so every function keeps `signatures`. First: it decides your stated target.
2. **(implementation)** `main`'s error texts kept through the refactors, at the cost of a
   30-line diagnosis beside `match` until the derived texts land (4.7). Recommended.
3. **(how declarations read)** A declared `int` takes `int?` and lists in a scalar function but not
   inside an aggregate's `list(int)` (4.1): `main`'s behaviour, written down. Recommended to
   confirm.
4. **(implementation)** `TypePattern` separate from `TypeValue` (4.2). Recommended.
5. **(language, deferred)** How several arguments decide one `T`, a `?` in a parameter, `T?` in a
   result: not needed by this work; decided with sort's `=(T, T)` (4.3, 7).
6. **(implementation)** What nodes hold: one `CallSignature` for `FunctionNode` and `AggregateNode`
   (4.4), and the PR split with it first as groundwork (8). Recommended. This reverses the recorded
   order: generic signatures' first PR before variadic parameters.
7. **(language, later)** Error texts derived from the declarations (4.7), its own proposal.

PR 2 also updates `docs/implementation/invariants.md` invariant 13 ("an aggregate node its
aggregate's signature for the elements it folds"), which it makes false.
