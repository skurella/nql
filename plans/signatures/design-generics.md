# Generic signatures: design

Status: draft, revised after review round 1. Branch `generic-signatures-design`, on `main` at
`54fecf4` (#182).

## 1. Goal

Every function declares its signatures, and the LQP builder types every call from them. A
declared parameter type may hold a **type variable** (`T`). A call's types come from matching the
arguments' types against the declared ones, which gives a **substitution** for the variables, and
from applying that substitution to the declared result.

The targets named by the owner:

- `count(list(T)) -> int` and `single(list(T)) -> T`, in place of the hand-typed
  `CountFunction.signature_for` and `SingleFunction.signature_for`.
- One declaration per aggregate: `sum(list(int)) -> int` and `sum(list(float)) -> float`, in place
  of element-typed `Signature`s plus a separate untyped `parameters`.
- List functions' parameters get types (`Parameter[None]` goes), all but `group`'s `by:` and
  `into:` (owner decision: they need types for an argument applied to each element).
- `Function.signatures_parameters()` becomes `function.signatures`.

## 2. Terms

Each is defined once, in terms of the repo's existing ones.

- **Hand-typed function**: a function whose `build` computes its call's types itself instead of
  reading them from declared signatures. On `main`: `count`, `single`, `group`, `flatten`,
  `has_value`.
- **Type variable**: a name, `T`, standing for one whole type (`NqlType`: a primitive, struct or
  list, optional or not) that each call decides.
- **Type pattern**: a declared parameter or result type, written like a type of the language
  (`int`, `list(int)`, `int?`) but which may hold type variables (`list(T)`) and holds no
  alignments.
- **Match**: an argument's type matches a type pattern when the pattern's variables can be replaced
  by types that make the two the same, apart from alignments and the implicit conversions in
  section 4.3.
- **Substitution**: what a match gives: a type for each variable. Applying it to a pattern
  replaces each variable by its type. (Not to be confused with *binding* an argument to a
  parameter, `planner/arguments.py`.)
- **Call signature**: a declared signature as one call uses it: whole types (`NqlType`) for each
  parameter and for the result. The variadic-parameters work uses the same record for a variadic
  parameter expanded per argument (section 9).

## 3. What `main` has today (context)

| Where | What it does | Why it exists |
| --- | --- | --- |
| `Signature.parameters: tuple[Parameter[PrimitiveType], ...]`, `result: PrimitiveType` (`functions/signatures.py`) | A scalar function's or aggregate's parameter and result as element kinds | Signatures cannot say a list or a variable |
| `ScalarAggregateFunction` (`functions/declarations.py`) | Declares `sum`'s `(operand: int)` and `(operand: float)` for *one element*, then checks by hand that the element is not a list and not optional | Same |
| `ListFunction.parameters = (positional_parameter("operand"),)` | A second, untyped declaration of the aggregate's parameter, `Parameter[None]` | Binding needs parameters every function has; signatures don't cover list functions |
| `CountFunction.signature_for`, `SingleFunction.signature_for` | Type a call by hand: `count` takes any element, `single` gives its element | No `T` |
| `AggregateSignature` (`functions/kernels.py`) | The signature an `AggregateNode` holds: whole types for element and result | A call signature under another name |
| `Function.signatures_parameters()`, read by `planner/arguments.py` and `Builder._operator` | Maps a number of positional arguments to untyped parameters, derived from signatures or from `parameters` | Two declaration forms |
| `GroupFunction`, `FlattenFunction`, `HasValueFunction` | Untyped `parameters`; `build` checks the input by hand | No types for list functions |

What calls give on `main` (university and optional catalogs; `marks: list(int?)`,
`zs: list(int)?`, `nested: list(list(int)?)`, `mark: int?`, `flag: bool?`):

| Query | Result on `main` |
| --- | --- |
| `count(courses.lectures)` | `3` : `int` |
| `sum(students.cohort)` | `6071` : `int` |
| `avg(students.cohort)` | `2023.6666666666667` : `float?` (cohorts cast to float) |
| `count(marks)` | `3` : `int` |
| `single(marks)` | type `int?` (run-time error: three elements) |
| `sum(students.name)` | error: aggregate 'sum' not supported for this type |
| `avg(courses.lectures.week)` | error: aggregate 'avg' takes a list of scalar elements, but each element here is a list; flatten first: avg(flatten(...)) |
| `sum(marks)` | error: aggregate 'sum' takes a list of elements that are not optional |
| `count(zs)` | unsupported: aggregate 'count' of an optional list is not supported yet |
| `1 + mark` | `int?` |
| `flag or true` | `true` : `bool?` |
| `[1, mark]` | `[1, null]` : `list(int?)` |
| `has_value(marks)` | `[true, false, true]` : `list(bool)` |
| `flatten(nested)` | `[1, 2]` : `list(int)` |

## 4. The design, component by component

### 4.1 What a parameter type describes (language)

Every call is evaluated once per row of the enclosing context `K`. What a declared parameter type
describes depends on the kind of function, and two rules of the language apply before matching.
Neither rule is written in any signature.

- **A list function's parameter** describes its argument per row of `K`: the part of the
  argument's type past `K`'s axes. `count(list(T))` says that per row of `K` `count` takes a list,
  and `T` is its element type. This is what the docs already say in words: an aggregate folds the
  first axis of its operand past `K`.
- **A scalar function's parameter** describes one element as the function applies to it. Pointwise
  application (`docs/language/operators.md`) goes through the lists past `K` of the one argument
  that has them, and the other arguments are lifted to it (`docs/implementation/lifts.md`). So `1 +
  students.cohort` matches `+(left: int, right: int) -> int` once per cohort.
- **Null propagation types every call.** Where an argument is optional where its parameter is not,
  the call's result is optional. On `main`, `1 + mark` is `int?`, and so is `flag or true`, though
  `or` computes `true` there: `takes_null_and_error_elements` changes what the kernel computes,
  not the type. For aggregates the docs plan the same rule (`docs/language/aggregates.md`: "a null
  list gives null"; `count(zs)` is `int?`); `main` raises "not supported yet", and still will after
  this work. Only the place of that check moves.

### 4.2 `TypePattern` (implementation)

**Purpose.** A declared parameter or result type: a type without alignments that may hold type
variables.

**Where.** `functions/patterns.py` (new; `signatures.py` imports it).

**What it holds.**

```python
@dataclass(frozen=True)
class TypeVariable:
    """`T`: stands for one whole type that each call decides."""
    name: str


@dataclass(frozen=True)
class ListPattern:
    """`list(item)`."""
    item: TypePattern


@dataclass(frozen=True)
class TypePattern:
    """A declared type: a primitive, a list pattern or a type variable, and,
    for a primitive or a list, whether it is optional. A variable stands for
    a whole type, `?` included, so it has no `optional` of its own."""
    kind: PrimitiveType | ListPattern | TypeVariable
    optional: bool = field(kw_only=True)
```

- **Where `?` may appear.** A result may be optional: `min(list(int)) -> int?`. A parameter's
  pattern holds no `?` (asserted), since no function needs one: `has_value` finds its optional
  level itself (section 6.2) and null propagation covers the outer `?`. A `?` inside a parameter
  would need a rule (Kotlin, Swift and C# let a `T?` parameter take a `T` as well), decided when a
  function needs it.
- **No struct pattern.** No function needs one now; `group` checks that its input's elements are
  structs (section 6.1).
- **Who creates it.** Declarations in `functions/default_catalog.py`, through helpers that read
  like the language (4.5). **Who reads it.** `match` (4.3), `choose_signature` (4.4).
- **Relation to `TypeValue`** (context). Since #182, `values.py`'s `TypeValue` with `ListKind` is a
  type without alignments as a value, and its text is how the language writes a type
  (`list(int?)?`). A type pattern without variables says the same. They stay separate (a value
  never holds a variable, and a declaration never needs to be a value); `TypeValue`'s text is the
  precedent if a pattern is ever printed.

### 4.3 Matching (implementation)

```python
def match(
    patterns: tuple[TypePattern, ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
) -> Match | None:
    """How `arguments` fit `patterns`, or None. A `Match` holds the
    substitution and, per argument, the implicit conversion it needs or None."""
```

The rules, applied to each argument after section 4.1 has removed what pointwise application and
null propagation account for:

1. **Structure agrees exactly, apart from alignments.** A list pattern meets a list that is not
   optional; a primitive pattern meets a primitive that is not optional.
2. **A variable takes the whole type it meets**, its `?` and alignments included: `single(marks)`
   gives `T = int?`, so the result is `int?` as on `main`; `count(courses.lectures)` gives
   `T = list({week: int, title: text})`.
3. **A variable met by several arguments** takes their common type, `common_type` as a list
   literal's elements do (section 5; decision for the owner). No function on `main` needs it yet.
4. **An implicit conversion applies to an element primitive.** Where the pattern has a primitive
   and the argument a different primitive at the same place, the argument matches if the type
   catalog declares an implicit conversion between them (`int` to `float`). This covers both
   conversions on `main`: a scalar function's operand (`1 + 2.5`) and an aggregate's elements
   (`avg` of ints). The builder casts the argument as today; a `CastNode` casts every element of a
   list. A variable never converts.

Applying the substitution to the result replaces each variable by its type. No declared result
writes a list of its own (`count` gives `int`, `single` gives `T`), so applying it never needs a
new alignment; asserted, until a function needs it. A result that is a list from a variable keeps
its alignments, and `AggregateNode` still mints fresh ones for the result's first lists
(`with_fresh_first_lists`), as today: alignments are the node's business, not the signature's.

### 4.4 `Signature`, `CallSignature`, `choose_signature` (implementation)

```python
@dataclass(frozen=True)
class Signature[Declarer, Apply]:
    parameters: tuple[Parameter[TypePattern | None], ...]   # None: typed by the function's `build`
    result: TypePattern | None                              # None: typed by the function's `build`
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)


@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it: the types its patterns
    matched, as the kernel sees them."""
    declared: Signature[Declarer, Apply]
    # Per argument, the type the pattern matched, after any conversion:
    # for a scalar function one element (`int`), for a list function the
    # argument per row of K (`list(int)`, with its alignments).
    parameters: tuple[Parameter[NqlType], ...]
    # The declared result with the substitution applied (`int?` for `min`).
    # The `?` from null propagation is added by the node's output type, not here.
    result: NqlType

    @property
    def apply(self) -> Apply: return self.declared.apply

    @property
    def declared_by(self) -> Declarer: return self.declared.declared_by
```

`choose_signature(signatures, arguments, type_catalog)` keeps its rule: of the signatures that
match, the one needing the fewest conversions; a tie is an error. It returns the call signature and
the conversions. Its arguments are the types section 4.1 describes per kind of function.

What `CallSignature` replaces: `AggregateSignature` (its `element` is `parameters[0]`'s element;
`result` is `result`); sort's planned `ScalarSignature`; the variadic branch's `CallSignature`
(once it holds `Parameter[NqlType]`, as the parent session agreed).

### 4.5 Declarations under the design

Every `Function` has `signatures: tuple[Signature, ...]`. Helpers in `functions/patterns.py`:
`pattern(INT)` is `int`, `optional(INT)` is `int?`, `list_of(p)` is `list(p)`, and
`T = TypeVariable("T")`. One aggregate in full:

```python
def _operand(pattern: TypePattern) -> tuple[Parameter[TypePattern], ...]:
    """The parameter of a unary operator or of an aggregate."""
    return (
        Parameter(name="operand", type=pattern, passed_by=PassedBy.POSITION, default=None, example=None),
    )

"sum": AggregateFunction(
    "sum",
    signatures=(
        Signature(_operand(list_of(pattern(INT))), pattern(INT), _typed_fold(int, _sum_from(0))),
        Signature(_operand(list_of(pattern(FLOAT))), pattern(FLOAT), _typed_fold(float, _sum_from(0.0))),
    ),
    takes_error_elements=False,
),
```

The rest, in the notation of the docs:

| Function | Signatures |
| --- | --- |
| `count` | `count(operand: list(T)) -> int` |
| `single` | `single(operand: list(T)) -> T` |
| `sum` | `sum(operand: list(int)) -> int`, `sum(operand: list(float)) -> float` |
| `min`, `max` | `(operand: list(int)) -> int?`, `(operand: list(float)) -> float?` |
| `avg` | `avg(operand: list(float)) -> float?` |
| `any`, `all` | `(operand: list(bool)) -> bool` |
| scalar functions | as today, each type a primitive pattern: `+(left: int, right: int) -> int`, … |
| `has_value` | `has_value(operand: T)`, result typed by `build` (6.2) |
| `flatten` | `flatten(input: list(T))`, result typed by `build` (6.3) |
| `group` | `group(input: list(T), by:, into:)`, `by:`/`into:` and result typed by `build` (6.1) |

What goes: `CountFunction`, `SingleFunction`, `ScalarAggregateFunction` (one `AggregateFunction`
with `signatures`), `optional_result` (the result pattern says `?`), `Aggregate.signature_for`,
`AggregateSignature`, `ListFunction.parameters`, `positional_parameter`,
`_check_list_function_parameters` (its checks move to `Signature.__post_init__`),
`signatures_parameters()`.

### 4.6 What nodes hold (implementation)

- `FunctionNode.signature: CallSignature[ScalarOp, ScalarApply]`. Its `__post_init__` checks the
  arguments' element kinds against the call signature's parameters, as it checks
  `parameter_types` today, and that the call signature's `declared` is one of the function's.
- `AggregateNode.signature: CallSignature[Aggregate, AggregateApply]`, in place of
  `AggregateSignature`; its checks read `parameters[0]`'s element and `result` where they read
  `element` and `result` today. The executor reads `apply` and `declared_by` as now.
- `HasValueNode`, `FlattenNode`, `GroupByNode` hold no signature: they have no kernel.

Neither the plan text, the plan graph nor the executor reads a signature beyond `declared_by.name`,
the parameters' names and `apply`, so nothing displayed changes.

### 4.7 Binding: `signatures` replaces `signatures_parameters()` (implementation)

`call_parameters` (`planner/arguments.py`) reads names, `passed_by` and defaults from
`function.signatures`: the parameters of the signatures with as many parameters passed by position
as the call gives. The check that such signatures name their parameters alike moves from
`ScalarFunction.__post_init__` to `Function`. `Builder._operator` checks the same. The
variadic-parameters work later turns this into `Signature.for_call`.

### 4.8 Errors (implementation in this work; one form later)

The refactors keep `main`'s messages. Where no signature matches, the function diagnoses why with
`main`'s hand checks, in `main`'s order (`sum(grid)`, an optional list of lists, stays "not
supported yet" rather than "flatten first"; `any(marks)` stays "not supported for this type" while
`sum(marks)` says "not optional"). One message form for every function, such as "function 'sum'
takes list(int) or list(float), got list(text)", is a separate later proposal: it needs its own
decisions (showing `T` to users, how a wide struct type is written, how an operator's lifted
argument is described) and its own before/after review.

## 5. Binding `T` when several arguments meet it (language; decision for the owner)

No function on `main` has a variable in two parameters. It arrives with `=(T, T) -> bool` on
structs (the sort work, now), `union(list(T), …)` and a value `coalesce(T, T)`. The options when
the arguments' types differ:

- **Common type, as a list literal**: `T` takes `common_type` of the arguments' types, which `main`
  already uses for a list literal's elements: optional where any is, alignments unified, no
  conversion between primitives. `[1, mark]` is `list(int?)`; `[1, 2.5]` is an error.
- **Common type with implicit conversions**: as above, and also a primitive that converts to the
  others' by an implicit conversion, with a cast: as `??` does today. Then `[1, 2.5]` should become
  `list(float)` too, for consistency.
- **Exact**: every argument the same type. `=(T, T)` on `{a: 1}` and `{a: mark}` would be an
  error, though a list literal of the two is not.

Recommendation: the first. It is the rule the language already has for "several values, one
type", so no new corner case; conversions can be added to both places at once later. The example
table for the owner comes with this decision.

## 6. What stays typed by `build`, and why

A signature may leave a parameter's type or its result as `None`: "typed by the function's
`build`". This is the honest form where a pattern would describe less than `build` checks: a
declared result that is false for some calls would mislead every reader of the signatures.

### 6.1 `group`

`input: list(T)` per row of `K`. `T` must be a struct, which `build` checks ("group requires a
struct"); a constraint on `T` could say it (section 7). `by:` and `into:` are applied to each
element; their types stay `None` (owner decision). The result is built from the `by:` and `into:`
structs, so `build` types it.

### 6.2 `has_value`

Since #185 it tests the outermost `?` of its argument going inward from `K`, through lists that are
not optional: `has_value(marks)` is one bool per mark. Its operand is `T` (any type); `build` finds
the level, raises "has_value needs an optional value" where there is none, and types the result,
whose lists depend on that level.

### 6.3 `flatten`

`docs/language/flatten.md` fixes that `flatten` concatenates *every* list level past `K`:
`flatten(degrees.years.modules)` is every module, and a null inner list adds no elements. No
pattern says "every level", so its input is `list(T)` and `build` checks that `T` is a list and
types the result.

## 7. Constraints on a type variable (not now)

`group` needs "`T` is a struct"; sort's comparisons need "`T` has an order". Rust (trait bounds),
Haskell (`Ord a =>`), Swift (`T: Comparable`) and PostgreSQL (per-type operator lookup) all add a
constraint to the variable. `TypeVariable` can gain one later, checked by `match`. Not proposed
now: overloads cover the numeric aggregates, and `group` keeps its check.

## 8. How languages in common use do it (context)

- **Rust, TypeScript, Swift, Haskell**: generic functions; a call's types come from unifying
  argument types with parameter types. NQL needs only one-way matching, since the arguments' types
  are known.
- **PostgreSQL**: polymorphic pseudo-types `anyelement` and `anyarray`; all `anyelement` parameters
  of a call get one type. An overloaded function is chosen by fewest casts, as `choose_signature`
  does.
- **DuckDB**: functions declared over templated types (`list_extract(LIST(T), BIGINT) -> T`).
- **C#**: lifted operators: `int + int` applied to an `int?` gives `int?` without a declaration,
  the null propagation of 4.1.

## 9. Relation to other work (context)

- **Variadic parameters** (to be redone on `main` by the parent session): its call signature
  expands a variadic parameter per argument; it will hold `Parameter[NqlType]` and `result:
  NqlType`, the shape of 4.4, so there is one record.
- **sort's refactor** adds `ScalarOp.signature_for` returning a `ScalarSignature` with
  `Parameter[NqlType]`: the same record, and the hand-typing this design removes from aggregates.
  Its struct comparison is a hand-typed `=(T, T)` until section 5 (and section 7 for order) are
  decided.
- Three efforts need `CallSignature`. It is shared groundwork, so it is proposed as its own first
  PR (section 10); the orchestrator proposes to the owner which session does it.

## 10. PR split (recommendation)

1. **Refactor: one call signature.** `CallSignature` with whole types, held by `FunctionNode` and
   `AggregateNode`; `AggregateSignature` goes; `signature_for` returns a call signature. No type
   patterns yet. Shared groundwork for generics, variadic parameters and sort.
2. **Refactor: aggregates declared by type patterns.** `TypePattern`, `match`; `Signature` over
   patterns (scalar functions declare primitive patterns); one `AggregateFunction`; `count` and
   `single` declare `list(T)`; `CountFunction`, `SingleFunction`, `ScalarAggregateFunction`,
   `signature_for` go. Messages unchanged (4.8). No output changes, checked with `querydiff`.
3. **Refactor: every function declares signatures.** `has_value`, `flatten`, `group` declare
   them; `signatures_parameters()` and `ListFunction.parameters` go; binding reads `signatures`.

Later, separately: one error form (4.8); `T` across several arguments in a declared function once
section 5 is decided (sort's comparisons).

## 11. Decisions for the owner

1. **(language)** What a parameter type describes (4.1): a list function's per row of `K`, a scalar
   function's per element; null propagation types every call. Recommended. The others depend on it.
2. **(language)** A variable met by several arguments takes their common type, as a list literal's
   elements do (5). Recommended.
3. **(implementation)** A signature may leave a parameter type or its result to `build`
   (`None`), for `group`, `has_value`, `flatten` (6). Recommended.
4. **(implementation)** The PR split, with the call signature first as shared groundwork (10).
