# Generic signatures: design

Status: draft, revised after review round 2. Branch `generic-signatures-design`, on `main` at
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
- List functions' parameters get types (`Parameter[None]` goes), all but `group`'s `by:` and
  `into:` (owner decision: they need types for an argument applied to each element).
- `Function.signatures_parameters()` goes (section 4.6 says what replaces it, and why it cannot be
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
  The rules for optional operands and lists in `docs/language/operators.md` (pointwise application
  through the one argument with lists past `K`, the others lifted to it; a null operand gives null)
  are applied first and unchanged: the argument's lists and every `?` on its way to the element are
  removed, and the element's own `?` too. So `1 + students.cohort` matches `+(left: int, right:
  int) -> int` per cohort, and `mark = 2.5` matches `=(left: float, right: float)` with `mark`
  converted; whether the result is optional is decided by those rules, as today.
- **A list function's parameter** is matched against the argument per row of `K`: the part of its
  type past `K`'s axes. `count(list(T))` says that per row of `K` `count` takes a list, and `T` is
  its element type, as the docs say in words ("an aggregate folds the first axis of its operand past
  `K`"). Where that part is optional, `main` raises "not supported yet" for aggregates and `flatten`
  before matching, and still will; `docs/language/aggregates.md` plans "a null list gives null",
  which will remove the `?` before matching and add it to the result.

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
    """`list(item)`, or `list(item)?`."""
    item: TypePattern
    optional: bool = field(kw_only=True)


@dataclass(frozen=True)
class TypeVariable:
    """`T`: stands for one whole type that each call decides, `?` included."""
    name: str


type TypePattern = PrimitivePattern | ListPattern | TypeVariable
```

- **Where `?` may appear.** Only in a result: `min(list(int)) -> int?`. A parameter's pattern holds
  no `?` (asserted where a signature is declared): no function needs one, and a `?` in a parameter
  needs a rule of its own (Kotlin, Swift and C# let a `T?` parameter take a `T` as well), decided
  when a function needs it.
- **No struct pattern.** No function needs one now; `group` checks that its input's elements are
  structs itself (4.5).
- **Who creates it.** Declarations in `functions/default_catalog.py`, through `PrimitivePattern`,
  `ListPattern` and `TypeVariable` directly or small local helpers named for what they declare
  (`_operand`, as today). **Who reads it.** `match` (4.3), and the error messages (4.7).
- **Relation to `NqlType` and `TypeValue`** (context). `NqlType` holds alignments; `TypeValue`
  (with `ListKind`, #182) is a type as a value, without alignments, and its text is how the
  language writes a type (`list(int?)?`). A pattern adds variables. It could instead be `TypeValue`
  with a variable kind; kept separate because a value never holds a variable and a declaration is
  never a value. `TypeValue`'s text is the precedent for printing a pattern.

### 4.3 Matching (implementation)

```python
def match(
    patterns: tuple[TypePattern, ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
) -> Match | Mismatch:
    """How `arguments` fit `patterns`. A `Match` holds the substitution and,
    per argument, the implicit conversion it needs or None; a `Mismatch`
    says which argument does not fit."""
```

The rules, applied to what 4.1 matches:

1. **Structure agrees exactly, apart from alignments.** A list pattern meets a list that is not
   optional; a primitive pattern meets the same primitive, not optional.
2. **A variable takes the whole type it meets**, its `?` and alignments included: `single(marks)`
   gives `T = int?`, so the result is `int?`, as on `main`; `count(courses.lectures)` gives
   `T = list({week: int, title: text})`.
3. **A variable appears in one parameter**, asserted where a signature is declared. How several
   arguments decide one variable is a language decision none of this work needs; it comes with the
   first function that has one (sort's `=(T, T)`, section 7).
4. **An implicit conversion applies to an element primitive.** Where the pattern has a primitive
   and the argument a different primitive at the same place, the argument matches if the type
   catalog declares an implicit conversion between them (`int` to `float`). This covers both
   conversions on `main`: a scalar function's operand (`1 + 2.5`) and an aggregate's elements
   (`avg` of ints). The builder casts the argument as today; a `CastNode` casts every element of a
   list. A variable never converts.

**Applying the substitution to a result** replaces each variable by its type, alignments included.
A list the result pattern writes itself (`list(T)`, as the planned `sort` will declare) gets a fresh
alignment, minted as the function's node says (`Minted.PICKED` for an aggregate's result). No
function in this work declares one. `AggregateNode` still mints fresh alignments for the result's
first lists (`with_fresh_first_lists`), as today.

**Ranking.** `choose_signature` keeps its rule: of the signatures that match, the one needing the
fewest conversions; a tie is an error. With one variable per parameter and no function declaring
both a variable and a concrete signature for the same parameters, no tie between them can arise;
section 7 lists the ranking rule as a question for the first function that needs it.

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
    """A kernel function's signature as one call uses it: the function, the
    types its parameters matched (after any conversion, as 4.1 describes per
    kind of function: one element for a scalar function, the argument per
    row of K for an aggregate), the result type with the substitution
    applied, and the implementation the executor calls."""
    declared_by: Declarer
    parameters: tuple[Parameter[NqlType], ...]
    result: NqlType
    apply: Apply
```

- `CallSignature` holds `apply` itself rather than reading it from a declared signature, so it does
  not need one: the variadic-parameters work computes its own `apply` (named arguments passed as
  keywords), and a call signature built before patterns exist (PR 1) has none to point at.
- It is `AggregateSignature` generalised: `element` becomes `parameters[0]`'s type, which is the
  whole list per row of `K`.
- The scalar functions' `ScalarSignature` that the sort work plans is the same record.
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
        Signature(_operand(ListPattern(INT_, optional=False)), INT_, _typed_fold(int, _sum_from(0))),
        Signature(_operand(ListPattern(FLOAT_, optional=False)), FLOAT_, _typed_fold(float, _sum_from(0.0))),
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
| `has_value` | parameters only: `(operand: T)` (decision 2) |
| `flatten` | parameters only: `(input: list(T))` |
| `group` | parameters only: `(input: list(T), by:, into:)`, `by:` and `into:` untyped |

What goes: `CountFunction`, `SingleFunction`, `ScalarAggregateFunction` (one `AggregateFunction`
with `signatures`), `optional_result` (the result pattern says `?`), `Aggregate.signature_for`,
`AggregateSignature`, `positional_parameter`, `signatures_parameters()`.

**`group`, `flatten`, `has_value` (decision 2 for the owner).** They have no result a pattern can
describe and no `apply`:

- `group`'s result is built from its `by:` and `into:` structs; it needs its input's elements to be
  structs.
- `flatten` concatenates *every* list level past `K` (`docs/language/flatten.md`):
  `flatten(degrees.years.modules)` is every module, and no pattern says "every level".
- `has_value` resolves the outermost `?` going inward from `K` (#185): `has_value(marks)` is one
  bool per mark, and `has_value(mark)` is one bool.

So each declares typed parameters, which binding reads and `match` checks, and its `build` types the
rest. The alternative, a `Signature` with `result=None` and `apply=None`, is what
`design-call-binding.md` (Alternative 3) rejected as temporary structure; for these three it would
be permanent, which is worse.

### 4.6 What replaces `signatures_parameters()` (implementation)

Every `Function` has `parameter_lists: tuple[tuple[Parameter[TypePattern | None], ...], ...]`: a
kernel function's are its signatures' parameters, the others declare one list. (`None` is only
`group`'s `by:` and `into:`.)

- `call_parameters` (`planner/arguments.py`) reads names, `passed_by` and defaults from the lists
  with as many parameters passed by position as the call gives. Signatures with the same number of
  parameters already name them alike (asserted, moved from `ScalarFunction.__post_init__` to
  `Function`), but their types differ (`sum`, `-`), so binding returns the parameters' **names**,
  not typed parameters: `Call.parameters` becomes `Call.parameter_names: tuple[str, ...]`.
- `Builder._operator` checks the same lists. The variadic-parameters work later expands a list per
  call here.

### 4.7 Errors when no declaration matches (decision 1 for the owner; language: the texts)

`main`'s aggregate messages come from hand checks made in a fixed order (the element's kind first,
then its shape): `sum(courses.lectures.title)` says "not supported for this type" but
`sum(courses.lectures.week)` says "flatten first", and `any(marks)` differs from `sum(marks)`.
Keeping those texts means keeping that second matcher beside `match`. The alternative derives every
message from `match`'s mismatch. The full comparison, with real queries, is presented to the owner
as decision 1; the proposed form is

`function 'sum' takes list(int) or list(float), got list(text)`

stating the declared parameter types and the argument's type as 4.1 matches it, written as the
language writes types (`TypeValue`'s text; a struct as `struct(name: text, cohort: int)`, per
`docs/language/data-model.md`). Messages that come from a function's own checks after matching
(`group requires a struct`, `has_value needs an optional value`, `flatten`'s "nothing to flatten")
stay.

## 5. How languages in common use do it (context)

- **Rust, TypeScript, Swift, Haskell**: generic functions; a call's types come from unifying
  argument types with parameter types. NQL needs only one-way matching, since the arguments' types
  are known.
- **PostgreSQL**: polymorphic pseudo-types `anyelement` and `anyarray`; an overloaded function is
  chosen by fewest casts, as `choose_signature` does. Its error: `function sum(text) does not
  exist`, with a hint.
- **DuckDB**: functions declared over templated types (`list_extract(LIST(T), BIGINT) -> T`); an
  error lists the candidate signatures, as 4.7 proposes.
- **C#**: lifted operators: `int + int` applied to an `int?` gives `int?` without a declaration,
  the rule 4.1 applies before matching a scalar function.

## 6. Relation to other work (context)

- **Variadic parameters** (to be redone on `main` by the parent session): its call signature, with
  a variadic parameter expanded per argument, is the record of 4.4.
- **sort's refactor** plans `ScalarOp.signature_for` returning a `ScalarSignature` with
  `Parameter[NqlType]`: the record of 4.4, and the hand-typing that PR 2 removes from aggregates.
  Which lands first is the orchestrator's to propose (AGENTS.md: features wait for the refactor that
  reshapes them).
- Three efforts need `CallSignature`: shared groundwork, proposed as its own first PR.

## 7. For the first function with a variable in several parameters (not this work)

Sort's `=(T, T)` on structs will need, as language decisions: how the arguments decide `T` (the
list literal's `common_type` unifies `?` but mints fresh alignments and does not convert, so
`[1, 2.5]` is an error while `1 = 2.5` and `mark ?? 2.5` convert); and how a signature with a
variable ranks against a concrete one (`1 = 2` matches both `=(int, int)` and `=(T, T)` with no
conversion). Constraints such as "`T` has an order" (Rust's trait bounds, Haskell's `Ord a =>`,
Swift's `T: Comparable`) and "`T` is a struct" for `group` come then too.

## 8. PR split (recommendation)

1. **Refactor: one call signature.** `CallSignature` (4.4), held by `FunctionNode` and
   `AggregateNode`; `AggregateSignature` goes; `signature_for` returns a call signature. No
   patterns yet. Shared groundwork for generics, variadic parameters and sort.
2. **Refactor: kernel functions declared by type patterns.** `TypePattern`, `match`; `Signature`
   over patterns; one `AggregateFunction`; `count` and `single` declare `list(T)`;
   `CountFunction`, `SingleFunction`, `ScalarAggregateFunction`, `signature_for` go. Error texts per
   decision 1: if derived from `match`, the texts change in this PR and its description lists every
   changed message; if kept, the hand checks stay as the diagnosis after a mismatch.
3. **Refactor: typed parameters for every function.** `parameter_lists`; `group`, `flatten`,
   `has_value` declare typed parameters; `signatures_parameters()`, `positional_parameter` and
   `Parameter[None]` go; binding returns names.

Each refactor compares the playground's outputs (plan text, plan graph, hover types, results,
errors) on `origin/main` and the branch for every query in `python/tests` and the web examples, and
runs `tools/querydiff.py compare origin/main` with generated queries, since PRs 2 and 3 replace
accept/reject logic.

## 9. Decisions for the owner

1. **(language: error texts)** When an aggregate's (or any function's) arguments match no
   declaration, the message is derived from the declarations (4.7), or `main`'s texts are kept with
   a second matcher. Recommended: derived. First, since PR 2's shape depends on it.
2. **(implementation)** `group`, `flatten`, `has_value` declare typed parameters only, not
   signatures, so not every function has `signatures` (4.5). Recommended.
3. **(implementation)** The PR split, with the call signature first as shared groundwork (8).
