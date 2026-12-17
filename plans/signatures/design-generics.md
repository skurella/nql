# Generic signatures: design

Status: draft, rewritten after review round 6, revised after round 7. Branch `generic-signatures-design`, on `main` at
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
- List functions' parameters get types, all but `group`'s `by:` and `into:` (owner decision: they
  need types for an argument applied to each element; until then their type is `None`).
- `Function.signatures_parameters()` becomes `function.signatures` (4.5, decision 1).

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
- **Match**: (the code's "fits", renamed: `NoSignature.NONE_FITS` becomes `NONE_MATCHES`) an argument's type matches a type pattern when the pattern's variables can be replaced
  by types that make the two the same, apart from alignments and the implicit conversions of 4.3.
- **Substitution**: what a match gives: a type for each variable. Applying it to a pattern replaces
  each variable by its type. (Not *binding* an argument to a parameter, `planner/arguments.py`.)
- **Call signature**: a kernel function's declared signature as one call uses it (4.4).
- **Diagnosis**: after no signature matches an aggregate call, `main`'s hand checks run to say why
  (4.7).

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

### 4.1 What a pattern is matched against

Every call is evaluated once per row of the enclosing context `K`. What a declared parameter type is
matched against depends on the kind of function. No query's meaning changes.

**A scalar function's parameter** is matched against the argument's element kind (`element_kind`:
every list and `?` on the way removed), as `main` does. Its patterns are primitives that are not
optional (asserted), so a struct element matches none (`{a: 1} + 1` is "not supported", as today).
The rules of `docs/language/operators.md` then apply unchanged: pointwise application through the
one argument with lists past `K`, the others lifted to it, and "a null operand gives null". So
`1 + students.cohort` matches `+(left: int, right: int) -> int` once per cohort, and
`mark = 2.5` matches `=(left: float, right: float)` with `mark` converted.

**A list function's parameter** is matched against the argument per row of `K`: the part of its
type past `K`'s axes. `count(list(T))` says that per row of `K` `count` takes a list, and `T` is
its element type ("an aggregate folds the first axis of its operand past `K`",
`AggregateFunction.build`). An aggregate's parameter is a list pattern (asserted). An optional list
there matches no list pattern (4.3 rule 1); `main` reports it as "not supported yet", and the
refactors keep that (4.7). `docs/language/aggregates.md` and `flatten.md` plan "a null list gives
null"; that feature will remove the `?` before matching and make the result optional.

So a declared `int` reads two ways: in a scalar function it also takes `int?` and lists, through
the operator rules; inside an aggregate's `list(int)` it takes neither. That is `main`'s behaviour,
written down; `docs/language/operators.md` already states the scalar half (context, no decision).

### 4.2 `TypePattern`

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
    """`T`: stands for one whole type that each call decides, `?` included."""
    name: str


type TypePattern = PrimitivePattern | ListPattern | TypeVariable
```

**Checked where parameters are declared** (`Signature.__post_init__` for what one signature
knows; `ScalarOp` and `Aggregate` for what depends on the kind of function): a parameter's
pattern holds no `?`; a variable appears in at most one parameter; a variable in a result appears
in a parameter; a scalar function's patterns are primitives; an aggregate's one parameter is a
list pattern. `?` appears only on a primitive in a result: `min(list(int)) -> int?`.

**Who creates it.** Declarations in `functions/default_catalog.py` (4.5). **Who reads it.** `match`
(4.3).

**Relation to `NqlType` and `TypeValue`** (decision 4). `NqlType` holds alignments; `TypeValue`
(with `ListKind`, #182) is a type as a value, without alignments, and its text is how the language
writes a type (`list(int?)?`). A pattern is a type without alignments, plus variables.

- *Separate `TypePattern` (recommended).* A value never holds a variable, so `TypeValue` and the
  executor never meet one. Cost: a third representation of a type, and a printer of its own when
  error texts need one (`TypeValue`'s text is the precedent).
- *`TypeValue` with a variable kind.* One representation and one printer. Cost: every reader of a
  `TypeValue` (the `list` and `?` type functions, `==` on types, the executor) must handle or rule
  out a variable, which no query can produce.

### 4.3 Matching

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

1. **Structure agrees exactly, apart from alignments.** A list pattern matches a list that is not
   optional; a primitive pattern matches the same primitive, not optional, so `avg(marks)` does
   not match `avg(list(float))`.
2. **A variable takes the whole type it meets**, its `?` and alignments included: `single(marks)`
   gives `T = int?`, so the result is `int?`, as on `main`; `count(courses.lectures)` gives
   `T = list({week: int, title: text})`.
3. **A variable appears in one parameter** (4.2). How several arguments decide one variable is a
   language decision none of this work needs (decision 5, section 7).
4. **An implicit conversion applies to an element primitive.** Where the pattern has a primitive
   and the argument a different primitive at the same place, both not optional, the argument
   matches if the type catalog declares an implicit conversion between them (`int` to `float`).
   This covers both conversions on `main`: a scalar function's operand (`1 + 2.5`) and an
   aggregate's elements (`avg` of ints). The builder casts the argument as today; a `CastNode`
   casts every element of a list. A variable never converts.

**Applying the substitution to a result** replaces each variable by its type, alignments included.
No result in this work writes a list itself, so none needs a new alignment; the first function
whose result does (`sort`'s `list(T) -> list(T)`) decides how. `AggregateFunction.build` still
mints fresh alignments for the result's first lists (`with_fresh_first_lists`), as today.

**`choose_signature`** keeps its inputs (a function's signatures, the argument types, the type
catalog), its filter by number of parameters, and its rule: of the signatures that match, the one
needing the fewest conversions; a tie is an error. A function does not declare a signature with a
variable and one without for the same number of parameters (asserted), so no tie between them can
arise. It returns a `SignatureChoice` holding the call signature and the conversions, or
`NoSignature`; it is the one entry point from declarations to a call signature, and tests that
build nodes by hand go through it, as they go through `signature_for` today.

### 4.4 `ParameterList`, `Signature`, `CallSignature`

```python
@dataclass(frozen=True)
class ParameterList:
    """A function's parameters for one way of calling it."""
    parameters: tuple[Parameter[TypePattern | None], ...]   # None: only group's by: and into:


@dataclass(frozen=True)
class Signature[Declarer, Apply](ParameterList):
    """A kernel function declared for one list of parameter types."""
    parameters: tuple[Parameter[TypePattern], ...]
    result: TypePattern
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)


@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it: per parameter, the
    argument's type that its pattern matched (4.1), after any conversion,
    with the argument's alignments; and the result pattern with the
    substitution applied. Whether the node's output is optional because an
    operand or the list is null is the node's output type, not this."""
    declared: Signature[Declarer, Apply]
    parameters: tuple[Parameter[NqlType], ...]
    result: NqlType
    # The declared signature's, unless the call wraps it (the variadic
    # work passes named arguments as keywords).
    apply: Apply

    @property
    def declared_by(self) -> Declarer:
        return self.declared.declared_by
```

- **One meaning for both nodes.** For `1 + mark`: parameters `int`, `int`, result `int`; the
  node's output is `int?` because a null operand gives null. For `avg(students.cohort)`: parameter
  `list(float)` (the cohorts' list, converted), result `float?`, since `avg` declares `-> float?`.
- **Node invariants.** `FunctionNode` checks, as today, that `declared` is one of its function's
  signatures, that each parameter's type is its argument's element kind, and that the result's kind
  is its output's element kind. `AggregateNode` checks that `parameters[0]`'s type is its operand
  per row of `K` apart from alignments, and that its output per row of `K` is `result` apart from
  the fresh first lists, as it checks `element` and `result` today.
- **What it replaces.** `AggregateSignature` (its `element` becomes `parameters[0]`'s type, the
  whole list per row of `K`), and the variadic branch's `CallSignature`, which already holds
  `declared` and its own `apply`.
- For `and` and `or`, whose kernel takes null elements (`takes_null_and_error_elements`), the
  parameters say `bool` though the kernel may get `null`; that flag says so, as today.

### 4.5 Declarations

Every `Function` has `signatures: tuple[ParameterList, ...]`; a kernel function's are all
`Signature`s: `ScalarFunction` and `AggregateFunction` redeclare `signatures` narrowed, which
pyright requires (`reportIncompatibleVariableOverride` otherwise; checked in a prototype). One aggregate in full:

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
| `has_value` | `ParameterList((operand: T))` |
| `flatten` | `ParameterList((input: list(T)))` (`list(list(T))` would reject `flatten(nested)`) |
| `group` | `ParameterList((input: list(T), by: None, into: None))` |

What goes: `CountFunction`, `SingleFunction`, `ScalarAggregateFunction` (one `AggregateFunction`
with `signatures`), `optional_result` (the result pattern says `?`), `Aggregate.signature_for`,
`AggregateSignature`, `ListFunction.parameters`, `positional_parameter`,
`signatures_parameters()`.

**`group`, `flatten`, `has_value`.** They have no result a pattern can describe and no `apply`:
`group`'s result is built from its `by:` and `into:` structs; `flatten` concatenates *every* list
level past `K` (`docs/language/flatten.md`), which no pattern says; `has_value` resolves the
outermost `?` going inward from `K` (#185), so its result's lists depend on the argument. Their
`build`'s checks are stricter than these patterns (`list(T)` matches `flatten(students)` and
`group(courses.lectures.week)`, which `main` rejects), so those checks stay as they are and decide.
Nothing reads these three functions' types except an assert, for `group` and `flatten`, that every
call they accept matches them (`has_value`'s `T` matches anything); binding reads only names,
`passed_by`, `default` and `example`. The types document the functions and keep the declarations
from drifting from `build`.

How they are declared is decision 1. Asked plainly: under A, `signatures` also holds entries with no
result and no `apply`, and the types of those three are read by nothing but an assert until the
error texts are derived from declarations (decision 7); the call's types still come from `build`.

```python
# A: a parameters-only base that Signature extends (recommended). Every function has `signatures`.
FlattenFunction("flatten", signatures=(ParameterList((input_(ListPattern(T)),)),))
# binding, for every function:
candidates = [s for s in function.signatures if positional_count(s) == len(positional)]

# B: parameters only, no shared base. Kernel functions have `signatures`, these three `parameters`.
FlattenFunction("flatten", parameters=(input_(ListPattern(T)),))
# binding needs a method every function implements, as today:
candidates = function.parameter_lists()   # signatures_parameters(), renamed and typed

# C: a Signature with result=None and apply=None. Rejected in design-call-binding.md
#    (Alternative 3) as temporary; for these three it would be permanent.
```

A meets the owner's target ("`signatures_parameters()` becomes `function.signatures`") for every
function, and gives variadic parameters one place to expand a parameter list per call
(`ParameterList.for_call`). Its cost: a reader that needs a result or `apply` reads a kernel
function's `signatures`, whose type says they are `Signature`s.

### 4.6 Binding

`call_parameters` (`planner/arguments.py`) returns the **candidate parameter lists**: the entries of
`function.signatures` with as many parameters passed by position as the call gives. Candidates
agree on their parameters' names, `passed_by`, `default` and `example`, and differ only in types
(`sum`, `-`); asserted per number of positional parameters, in `Function.__post_init__`, which every
function's class reaches. `Call.parameters` becomes `Call.parameter_names: tuple[str, ...]`, which
is all `ScalarFunction.build` reads (it asks for each argument by name); `_BuilderCall` reads
`passed_by`, `default` and `example` from the first candidate by name, since all agree. No typed
parameter stands in for the others. `Builder._operator` checks the same entries.
`choose_signature` picks among the signatures itself (4.3).

### 4.7 Errors when no declaration matches

**In this work: `main`'s texts and error kinds stay** (decision 2). For an aggregate, on a mismatch
the diagnosis runs `main`'s hand checks in `main`'s order to say why; they no longer decide whether
a call is accepted, and a diagnosis that finds no reason is an assertion failure. A tie keeps its
"ambiguous" message. Scalar functions keep today's "not supported" and "ambiguous" messages. For
`group`, `flatten`, `has_value` the checks stay as they are (4.5). Examples to keep:
`sum(courses.lectures.title)` "not supported for this type" but `sum(courses.lectures.week)`
"flatten first"; `any(marks)` and `sum(marks)` differ; `sum(mark)` "nothing to fold"; `count(zs)`
"not supported yet"; `group(department)` "group requires a struct"; `group({x: 1}, by: {x})` its
singleton message; `group(opt_rows)` "not supported yet"; `flatten(department)` "nothing to
flatten".

**Cost.** Telling `main`'s aggregate messages apart needs `main`'s element-kind choice, which looks
inside the list pattern, ignores lists and `?`, and asks whether any signature takes the element's
primitive: the body of today's `ScalarAggregateFunction.signature_for`, about 30 lines, kept as the
diagnosis beside `match` until the texts are derived from the declarations.

**Later, separately (decision 7).** Messages derived from the mismatch, for example `function 'sum'
takes list(int) or list(float), got list(text)`, and the diagnosis deleted. That proposal needs: a
form for several parameters (`flag = 1`) and for a scalar function, whose "got" is an element
(`list(1)` would read "takes type, got int"); a printer of types in the language's syntax,
including structs (hover writes `{name: text}`, the docs `struct(name: text)`, and `sum(courses)`
would print about 150 characters); and whether the hints (`flatten first`, `not optional`, `nothing
to fold beneath the enclosing context`) go.

## 5. How languages in common use do it (context)

- **Rust, TypeScript, Swift, Haskell**: generic functions; a call's types come from unifying
  argument types with parameter types. NQL needs only one-way matching, since the arguments' types
  are known.
- **PostgreSQL**: polymorphic pseudo-types `anyelement` and `anyarray`; an overloaded function is
  chosen by fewest casts, as `choose_signature` does.
- **DuckDB**: functions declared over templated types (`list_extract(LIST(T), BIGINT) -> T`); an
  error lists the candidate signatures.
- **C#**: lifted operators: `int + int` applied to an `int?` gives `int?` without a declaration, as
  NQL's operator rules do before a scalar function's patterns are read.

## 6. Relation to other work (context)

- **Variadic parameters** (to be redone on `main` by the parent session): its call signature is
  the record of 4.4, and under decision 1 A it expands a `ParameterList` per call.
- **sort's refactor** plans `ScalarOp.signature_for` with `Parameter[NqlType]` for struct
  comparisons. PR 1's `CallSignature` gives it the record for comparisons of primitives. A struct
  comparison has no declared signature to point at until `=(T, T)` is declared, which needs
  decision 5 (and, for order, a constraint on `T`, section 7). Which lands first is the
  orchestrator's to propose to the owner.

## 7. For the first function with a variable in several parameters (not this work)

Sort's `=(T, T)` on structs will need, as language decisions: how the arguments decide `T` (the
list literal's `common_type` unifies `?` but mints fresh alignments and does not convert, so
`[1, 2.5]` is an error while `1 = 2.5` and `mark ?? 2.5` convert); how a signature with a variable
ranks against a concrete one (`1 = 2` matches both `=(int, int)` and `=(T, T)` with no conversion);
`T?` in a result (the docs write `min, max | T | T?`, `aggregates.md:74`). Constraints such as "`T`
has an order" (Rust's trait bounds, Haskell's `Ord a =>`, Swift's `T: Comparable`) and "`T` is a
struct" for `group` come then too.

## 8. PR split (decision 6)

Branches are pushed as they are built; each PR is opened when the owner asks (`decisions.md`).

1. **Refactor: kernel functions declared by type patterns.** `TypePattern`, `match`; `Signature`
   over patterns; `CallSignature` (4.4), returned by `choose_signature` and held by `FunctionNode`
   and `AggregateNode`; one `AggregateFunction`; `count` and `single` declare `list(T)`;
   `AggregateSignature`, `CountFunction`, `SingleFunction`, `ScalarAggregateFunction`,
   `signature_for` go; the diagnosis (4.7). Updates `docs/implementation/invariants.md` invariant
   13 ("an aggregate node its aggregate's signature for the elements it folds").
2. **Refactor: every function declares its parameters.** Decision 1's form; `group`, `flatten`,
   `has_value` declare typed parameters, their checks unchanged, with the assert;
   `signatures_parameters()` and `positional_parameter` go; binding per 4.6.

A smaller first PR holding only `CallSignature` for `FunctionNode` was considered: variadic
parameters also rewrite `choose_signature` and binding, which PRs 1 and 2 reshape, so variadic
parameters wait for both anyway (AGENTS.md: features wait for the refactor that reshapes them), and
that split would only rewrite the hand-built `FunctionNode` tests twice.

**Order across sessions.** The order recorded earlier put variadic parameters first. Now: these two
PRs, then variadic parameters redone on them (the parent session agrees to redo them on this
work), then the `struct` type function. Under decision 1 A, variadic parameters expand a
`ParameterList` per call (`ParameterList.for_call`), with an assert that a variadic parameter's
pattern holds no variable until a function needs one.

**Checks.** Each PR compares the playground's outputs (plan text, plan graph, hover types, results,
errors) on `origin/main` and the branch for every query in `python/tests` and the web examples.
Both replace accept/reject logic, so they also run generated queries on both:
`tools/querydiff.py compare origin/main`, plus a grid of every list function over every catalog
path and form on all three catalogs (`querydiff` generates no `flatten` or `has_value` and nothing
on the optional catalog; a review round ran such a grid, about 28,000 queries, against a model of
the matching, with no difference).

## 9. Decisions for the owner

1. **(implementation)** How `group`, `flatten`, `has_value` are declared (4.5): A, entries without
   result or `apply` in `signatures`, so every function has `signatures` (recommended); or B,
   parameters only, with `signatures_parameters()` renamed and typed. Either way their types only
   document and are asserted until decision 7. First: it decides your stated target.
2. **(implementation)** `main`'s error texts kept through the refactors, at the cost of a 30-line
   diagnosis beside `match` until decision 7 (4.7). Recommended.
3. **(implementation)** What nodes hold: one `CallSignature` for `FunctionNode` and `AggregateNode`
   (4.4). Recommended.
4. **(implementation)** `TypePattern` separate from `TypeValue` (4.2). Recommended.
5. **(language, deferred)** How several arguments decide one `T`, a `?` in a parameter, `T?` in a
   result: none needed here; decided when sort declares `=(T, T)` (7).
6. **(implementation)** Two PRs, then variadic parameters on them, which reverses the recorded
   order (8). Recommended.
7. **(language, later)** Error texts derived from the declarations (4.7), its own proposal.

Context, already the owner's: `group`'s `by:` and `into:` stay untyped (`None`).
