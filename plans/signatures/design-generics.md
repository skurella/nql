# Generic signatures: design

Status: draft for review. Branch `generic-signatures-design`. Built on `main` at `c161806`.

## 1. Goal

Every function declares its signatures, and the LQP builder types every call from them. A
declared parameter type may hold a **type variable** (`T`); a call's types come from matching the
arguments' types against the declared ones, which binds each variable, and **substituting** the
bindings into the result.

The targets named by the owner:

- `count(list(T)) -> int` and `single(list(T)) -> T`, in place of the hand-typed
  `CountFunction.signature_for` and `SingleFunction.signature_for`.
- One declaration per aggregate: `sum(list(int)) -> int` and `sum(list(float)) -> float`, in place
  of element-typed `Signature`s plus a separate untyped `parameters`.
- List functions' parameters get types (`Parameter[None]` goes), all but `group`'s `by:` and
  `into:` (owner decision: they need types for an argument applied to each element).
- `Function.signatures_parameters()` becomes `function.signatures`.

## 2. Terms

Each defined once, in terms of the repo's existing ones.

- **Type variable**: a name, `T`, standing for one whole type (`NqlType`: a primitive, struct or
  list, optional or not) that a call decides.
- **Type pattern**: a declared parameter or result type, written like a type of the language
  (`int`, `list(int)`, `int?`) but which may hold type variables (`list(T)`, `T?`) and holds no
  alignments.
- **Match**: an argument's type matches a type pattern when the pattern's variables can be bound to
  types that make the two the same, apart from alignments. Matching gives the **bindings**.
- **Substitution**: a type pattern with each variable replaced by its binding.
- **Call signature**: a declared signature as one call uses it: each parameter's type and the
  result's type are whole types after substitution. The `variadic-parameters` branch introduces
  the same record for a variadic parameter expanded per argument; see section 9.

## 3. What `main` has today (context)

| Where | What it does | Why it exists |
| --- | --- | --- |
| `Signature.parameters: tuple[Parameter[PrimitiveType], ...]`, `result: PrimitiveType` (`functions/signatures.py`) | A scalar function's or aggregate's parameter and result as element kinds | Signatures cannot say a list, an optional or a variable |
| `ScalarAggregateFunction` (`functions/declarations.py`) | Declares `sum`'s `(operand: int)` and `(operand: float)` for *one element*, then checks by hand that the element is not a list and not optional | Same |
| `ListFunction.parameters = (positional_parameter("operand"),)` | A second, untyped declaration of the aggregate's parameter, `Parameter[None]` | Binding needs parameters every function has; signatures don't cover list functions |
| `CountFunction.signature_for`, `SingleFunction.signature_for` | Type a call by hand: count takes any element, single gives its element | No `T` |
| `AggregateSignature` (`functions/kernels.py`) | The resolved signature an `AggregateNode` holds: whole types for element and result | Same record as a call signature, under another name |
| `Function.signatures_parameters()` (`functions/declarations.py`), read by `planner/arguments.py` and `Builder._operator` | Maps a positional count to untyped parameters, derived from signatures or from `parameters` | Two declaration forms |
| `GroupFunction`, `FlattenFunction`, `HasValueFunction` | Untyped `parameters`; `build` checks the input's shape by hand | No types for list functions |

What each call gives on `main` (run on the university and optional catalogs):

| Query | Result on `main` |
| --- | --- |
| `count(courses.lectures)` | `3` : `int` |
| `sum(students.cohort)` | `6071` : `int` |
| `avg(students.cohort)` | `2023.6666666666667` : `float?` (cohorts cast to float) |
| `sum(students.name)` | error: aggregate 'sum' not supported for this type |
| `avg(courses.lectures.week)` | error: aggregate 'avg' takes a list of scalar elements, but each element here is a list; flatten first: avg(flatten(...)) |
| `sum(marks)` (`marks: list(int?)`) | error: aggregate 'sum' takes a list of elements that are not optional |
| `count(1)` | error: aggregate 'count' operand has nothing to fold beneath the enclosing context |
| `count(zs)` (`zs: list(int)?`) | unsupported: aggregate 'count' of an optional list is not supported yet |
| `has_value(marks)` | `[true, false, true]` : `list(bool)` |
| `has_value(1)` | error: has_value needs an optional value |
| `flatten(nested)` (`nested: list(list(int)?)`) | `[1, 2]` |

## 4. The design, component by component

### 4.1 What a parameter type describes (language)

A function's arguments are evaluated once per row of the enclosing context `K`. **A parameter type
describes one argument per row of `K`**, the part of its type past `K`'s axes. So `count(list(T))`
says: per row of `K`, `count` takes a list, and `T` is its element type. This is what the docs
already say in words ("an aggregate folds the first axis of its operand past `K`").

Two rules of the language apply on top, before matching, and are not written in any signature:

1. **Pointwise application** (scalar functions only, `docs/language/operators.md`): an argument that
   is a list where the parameter is not is lifted, each element meeting the parameter. `1 +
   students.cohort` matches `+(int, int) -> int` per cohort. List functions never lift: their
   parameter is the list.
2. **Null propagation** (every function): an argument that is optional where the parameter is not
   gives null without calling the function. Scalar functions do this today (`1 + mark` is `int?`).
   For aggregates the docs plan it (`docs/language/aggregates.md`: "a null list gives null"; `count(zs)`
   is `int?`) and `main` raises "not supported yet". The design makes it one rule for both kinds:
   matching strips the argument's outer `?` where the pattern's is absent, and the call signature
   records that the result is optional. Aggregates keep raising "not supported yet" until that
   feature lands; only the place of the check moves.

A pattern that says `?` itself matches only an optional argument (`has_value(T?)`, section 6.2).

### 4.2 `TypePattern` (implementation)

**Purpose.** A declared parameter or result type: a type without alignments that may hold type
variables.

**Where.** `functions/patterns.py` (new; `signatures.py` imports it).

**What it holds.**

```python
@dataclass(frozen=True)
class TypeVariable:
    """`T`: stands for one whole type a call decides."""
    name: str


@dataclass(frozen=True)
class ListPattern:
    """`list(item)`."""
    item: TypePattern


@dataclass(frozen=True)
class TypePattern:
    """A declared type: a primitive, a list pattern or a type variable, and
    whether it is optional. `T?` is TypePattern(TypeVariable("T"), optional=True)
    and matches an optional argument only, binding `T` to its type without the `?`."""
    kind: PrimitiveType | ListPattern | TypeVariable
    optional: bool = field(kw_only=True)
```

No struct pattern: no function needs one now (`group`'s input needs "a struct", section 6.1).

**Who creates it.** Declarations in `functions/default_catalog.py`, through helpers that read like
the language: `list_of(T)`, `T = TypeVariable("T")`, `INT_PATTERN`/`pattern(INT)`. **Who reads it.**
`match` and `substitute` (4.3), `choose_signature` (4.4), the error messages (4.8).

**Relation to `TypeValue`.** `nql/values.py`'s `TypeValue` is "a type without alignments" as a
value, and the `list-type-function` branch extends it to `list(T)`. A type pattern without
variables is the same thing. They could share one kind algebra later; this design keeps them
separate, since a value never holds a variable and a declaration never needs to be a value.

### 4.3 Matching and substitution (implementation)

```python
def match(
    pattern: TypePattern, argument: NqlType, bindings: Mapping[TypeVariable, NqlType],
    type_catalog: TypeCatalog,
) -> Match | None:
    """How `argument` fits `pattern` given earlier `bindings`: the new
    bindings, and the implicit conversion of the argument's element it needs,
    or None. Structure must agree exactly (lists, `?`), apart from alignments;
    a variable binds the whole type it meets, with its alignments; a variable
    already bound must meet the same type (`same_type(..., alignments=False)`);
    a primitive in the pattern takes the argument's primitive as it is or
    converted by one conversion the catalog declares implicit (int to float)."""

def substitute(pattern: TypePattern, bindings: Mapping[TypeVariable, NqlType], origin: Minted) -> NqlType:
    """`pattern` with its variables replaced by their bindings. A variable
    keeps its binding's alignments; each list the pattern itself writes
    gets a fresh alignment minted as `origin`."""
```

- **Alignments are the node's business, not the signature's.** A binding keeps the argument's
  alignments; `AggregateNode` still mints fresh ones for the result's first lists
  (`with_fresh_first_lists`), as today. `substitute` mints only for lists the pattern writes.
- **Conversions.** Today a conversion applies to a scalar argument's element (`1 + 2.5`) or to an
  aggregate's element (`avg` of ints casts the operand). Both are "the argument's element primitive
  converts to the pattern's primitive", where the rest of the structure agrees. A `CastNode` already
  casts every element of a list, so the builder casts the argument as today.
- **A variable never converts.** `T` binds what it meets.

### 4.4 `Signature`, `CallSignature`, `choose_signature` (implementation)

```python
@dataclass(frozen=True)
class Signature[Declarer, Apply]:
    parameters: tuple[Parameter[TypePattern], ...]   # was Parameter[PrimitiveType]
    result: TypePattern                              # was PrimitiveType
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)


@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it."""
    declared: Signature[Declarer, Apply]
    parameters: tuple[Parameter[NqlType], ...]   # each argument's type per row of K, after any conversion
    result: NqlType                              # per row of K, with `?` from null propagation
    # apply and declared_by: the declared signature's
```

`choose_signature(signatures, argument_types, type_catalog)` keeps its rule (the signature that fits
with the fewest conversions; a tie is an error) and returns a `SignatureChoice` holding the call
signature and the conversions. Its input becomes each argument's type per row of `K` after the
function kind's rules (4.1): for a scalar function, the element with `?` and the lifted list
removed; for a list function, `strip(type, len(K))`.

`AggregateSignature` goes: it is a `CallSignature` whose declarer is an aggregate. sort's planned
`ScalarSignature` (`Parameter[NqlType]`) is the same record for a scalar function.

### 4.5 Declarations under the design

Every `Function` has `signatures: tuple[Signature, ...]`.

```python
T = TypeVariable("T")

# Aggregates: one declaration each. `?` on a result: `min` of an empty list is null.
count  = AggregateFunction("count",  (sig([operand(list_of(T))], INT, _apply_count),), takes_error_elements=True)
single = AggregateFunction("single", (sig([operand(list_of(T))], T,   _apply_single),), takes_error_elements=True)
sum    = AggregateFunction("sum",    (sig([operand(list_of(INT))], INT, ...),
                                      sig([operand(list_of(FLOAT))], FLOAT, ...)), takes_error_elements=False)
min    = AggregateFunction("min",    (sig([operand(list_of(INT))], optional(INT), ...), ...), ...)
avg    = AggregateFunction("avg",    (sig([operand(list_of(FLOAT))], optional(FLOAT), ...),), ...)
any    = AggregateFunction("any",    (sig([operand(list_of(BOOL))], BOOL, _apply_any),), takes_error_elements=True)

# Scalar functions: unchanged apart from the type of a parameter.
"+": ScalarFunction("+", (sig([left(INT), right(INT)], INT, ...), sig([left(FLOAT), right(FLOAT)], FLOAT, ...)), ...)

# Other list functions: a signature types and binds their arguments; `build` still builds their node.
has_value = HasValueFunction("has_value", (sig([operand(optional(T))], BOOL, None),))
flatten   = FlattenFunction("flatten",   (sig([input(list_of(list_of(T)))], list_of(T), None),))   # section 6.3
group     = GroupFunction("group",       (sig([input(list_of(T)), by(APPLIED), into(APPLIED)], ..., None),))  # section 6.1
```

What goes: `CountFunction`, `SingleFunction`, `ScalarAggregateFunction` (one `AggregateFunction`
with `signatures`), `optional_result` (the result pattern says `?`), `Aggregate.signature_for`,
`AggregateSignature`, `ListFunction.parameters`, `positional_parameter`, `named_parameter`'s
untyped form, `_check_list_function_parameters` (its checks move to `Signature.__post_init__`),
`signatures_parameters()`.

What the hand checks become: "operand has nothing to fold", "takes a list of scalar elements …
flatten first", "takes a list of elements that are not optional", "not supported for this type" are
all "no signature matches" (4.8).

### 4.6 What nodes hold (implementation)

- `FunctionNode.signature: CallSignature[ScalarOp, ScalarApply]`. Its `__post_init__` checks the
  arguments' elements against the call signature's parameters, as it checks `parameter_types`
  today.
- `AggregateNode.signature: CallSignature[Aggregate, AggregateApply]`, in place of
  `AggregateSignature`; its checks read `parameters[0]`'s element and `result` as they read
  `element` and `result` today. The executor reads `apply` and `declared_by.takes_error_elements`
  as now.
- `HasValueNode`, `FlattenNode`, `GroupByNode` hold no signature: they have no kernel.

The plan text shows a signature's parameter types today only through node types; no display
change.

### 4.7 Binding: `signatures` replaces `signatures_parameters()` (implementation)

`call_parameters` (`planner/arguments.py`) reads names, `passed_by` and defaults from
`function.signatures`: the parameters of the signatures with as many parameters passed by position
as the call gives (the check that such signatures name their parameters alike moves from
`ScalarFunction.__post_init__` to `Function`). `Builder._operator` checks the same. With the
`variadic-parameters` work this becomes `Signature.for_call`; nothing here conflicts.

### 4.8 Errors when no signature matches (language: the message text)

One message for every function, stating the fact: the declared parameter types and the argument
types per row of `K`, written as the language writes types.

| Query | `main` | Proposed |
| --- | --- | --- |
| `sum(students.name)` | aggregate 'sum' not supported for this type | function 'sum' takes list(int) or list(float), got list(text) |
| `avg(courses.lectures.week)` | aggregate 'avg' takes a list of scalar elements, but each element here is a list; flatten first: avg(flatten(...)) | function 'avg' takes list(float), got list(list(int)) |
| `sum(marks)` | aggregate 'sum' takes a list of elements that are not optional | function 'sum' takes list(int) or list(float), got list(int?) |
| `count(1)` | aggregate 'count' operand has nothing to fold beneath the enclosing context | function 'count' takes list(T), got int |
| `has_value(1)` | has_value needs an optional value | function 'has_value' takes T?, got int |
| `1 + "a"` | operator '+' not supported for these types | unchanged (or the same form: operator '+' takes (int, int) or (float, float), got (int, text)) |

This is the one behaviour change in the work besides moving checks. The "flatten first" hint goes
unless the owner wants it kept. Needs a formatter of `NqlType` and `TypePattern` in the language's
syntax (`list(int?)`), which `main` lacks (`TypeFormatter` writes `int @ (A,)`).

## 5. Binding `T` when several arguments meet it (language; not needed yet)

No function on `main` has a variable in two parameters: `count`, `single`, `has_value`, `flatten`
and `group` each have one typed argument. It arrives with `=(T, T) -> bool` on structs (sort's
work), `union(list(T), …)` and a value `coalesce(T, T)`.

The options when the arguments' types differ:

- **Exact**: every argument meets the same type, apart from alignments. As the list literal does
  today: `[1, 2.5]` is an error ("the list literal's elements have different types").
- **Common type by implicit conversion**: `T` binds the one argument type the others convert to by
  a conversion declared implicit, and they are cast. As `??` does today (`mark ?? 2.5`) and as
  `1 + 2.5` does through its signatures.

Recommendation: decide it with the list literal, so `[1, 2.5]`, `coalesce(1, 2.5)` and
`union([1], [2.5])` agree; until then `match` binds exactly (4.3), which no current function can
notice.

## 6. What stays hand-typed, and why

### 6.1 `group`

`input: list(T)` where `T` must be a struct, and `by:`/`into:` are applied to each element. The
output's type is built from the `by:` and `into:` structs, which no pattern can describe. So
`group` declares a signature for binding and for its input's list shape, and keeps its `build`. The
struct requirement stays a hand check ("group requires a struct") unless the owner wants a
constraint on `T` (section 7). `by:` and `into:` get a marker pattern `APPLIED` ("applied to each
element; typed by the function") rather than `None`, so every parameter has a `TypePattern`.

### 6.2 `has_value`

Since #185 it tests the outermost `?` of its argument going inward from `K`, through lists that
are not optional: `has_value(marks)` is one bool per mark. That is a third application rule (like
pointwise application, but over any number of non-optional lists). Its signature `has_value(T?) ->
bool` holds at the level it resolves; `build` finds that level, then matches. Recommendation: keep
that walk in `build`.

### 6.3 `flatten` (language decision)

`flatten` concatenates *every* axis past `K`: `flatten(degrees.years.modules)` gives the modules.
`flatten(list(list(T))) -> list(T)` describes one level: with `T = list(module)` it would claim
`list(list(module))`. The options:

- Keep all levels; `flatten`'s `build` computes its result, and its signature only says "at least
  two levels" (`list(list(T))`) for matching and errors.
- Make `flatten` remove one level, so its signature is exact; `flatten(flatten(x))` for two.
  Python's `itertools.chain`, Haskell's `concat`, Kotlin's `flatten`, JavaScript's `flat()` and
  DuckDB's `flatten` remove one level; jq's `flatten` removes all by default.

Recommendation: the first, now; the second is a language change to weigh on its own.

## 7. Constraints on a type variable (not now)

`group` needs "`T` is a struct"; sort's comparisons need "`T` has an order". Rust (trait bounds),
Haskell (`Ord a =>`), Swift (`T: Comparable`) and PostgreSQL (`anyelement` plus a per-type lookup)
all add a constraint to the variable. The design leaves room: `TypeVariable` can gain a
`constraint` field, checked by `match`. Not proposed now: overloads cover the numeric aggregates,
and `group` and sort keep a hand check until a constraint is wanted twice.

## 8. How languages in common use do it (context)

- **Rust, TypeScript, Swift, Haskell**: generic functions with type parameters; the call's types
  are inferred by unifying argument types with parameter types. NQL needs only one-way matching
  (arguments are known), not unification.
- **PostgreSQL**: polymorphic pseudo-types `anyelement`, `anyarray`
  (`array_length(anyarray, int)`), resolved per call; all `anyelement` parameters must get the same
  type, with implicit casts tried for unknown literals. Overloaded functions are chosen by fewest
  casts, as `choose_signature` does.
- **DuckDB**: functions declared with templated types (`list_extract(LIST(T), BIGINT) -> T`), bound
  per call; an error lists the candidate signatures ("Candidate functions: …"), which 4.8 mirrors.
- **C#**: lifted operators: `int + int` applied to `int?` gives `int?` without declaring it, the
  null propagation of 4.1.

## 9. Relation to other work (context)

- **Variadic parameters** (`variadic-parameters` branch, to be redone on `main` by the parent
  session): its `CallSignature` expands a variadic parameter per argument. Generics extend the same
  record with substituted types. Agreed direction: one `CallSignature`, with `Parameter[NqlType]`.
  Whichever lands first introduces it.
- **sort's refactor** (`ScalarOp.signature_for` returning a `ScalarSignature` with
  `Parameter[NqlType]`): the same record for scalar functions. Its struct comparison is a
  hand-typed `=(T, T)`; it moves onto generics once constraints (section 7) and binding across
  arguments (section 5) are decided.

## 10. PR split (recommendation)

1. **Refactor: type patterns and call signatures.** `TypePattern`, `match`, `substitute`;
   `Signature` over patterns; `CallSignature` held by `FunctionNode`. Scalar functions declare
   primitive patterns; no output changes (checked with `querydiff`).
2. **Refactor: aggregates declared by signatures.** One `AggregateFunction`; `count` and `single`
   declare `list(T)`; `AggregateNode` holds the call signature; `AggregateSignature`,
   `signature_for`, `CountFunction`, `SingleFunction`, `ScalarAggregateFunction` go. Error texts
   unchanged (each hand check kept where it was, now after matching fails).
3. **Refactor: every function declares signatures.** `has_value`, `flatten`, `group` declare them;
   `signatures_parameters()`, `ListFunction.parameters` go; binding reads `signatures`.
4. **Behaviour: one error message when no signature matches** (4.8), with a type formatter in the
   language's syntax. Only error texts change.

## 11. Decisions for the owner

1. **(language)** A parameter type describes the argument per row of `K`; pointwise application and
   null propagation are rules on top, not part of signatures (4.1). Recommended.
2. **(language)** One error form when no signature matches (4.8), dropping the "flatten first"
   hint. Recommended; operators too, for consistency.
3. **(language)** `flatten` keeps removing every level (6.3). Recommended for now.
4. **(language)** Binding `T` across arguments: decided later with the list literal (5).
   Recommended.
5. **(implementation)** `TypePattern` separate from `TypeValue` (4.2); `APPLIED` for `by:`/`into:`
   (6.1); one `CallSignature` shared with the variadic and sort work (9).
6. **(implementation)** The PR split (10).
