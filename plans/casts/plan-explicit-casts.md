# Plan: explicit casts that never drop a `?`

PR A of the order the owner approved on 2026-12-18 ("get started on PR A").
Branch `explicit-casts`, from `origin/main`.

## Owner decisions this relies on (quoted in brief.md on `signatures-plans`)

- A cast of a list names the type of the whole value (direction decision 7).
- Q1: a value inside the cast's value that fails to convert fails the whole value.
- Q3: "all supported conversions should be possible with a single cast,
  including ... adding and dropping optionals". This PR does adding; dropping
  waits on Q2.
- The target is an ordinary expression, possibly limited to a constant, with no
  special resolution rules; evaluating type expressions while the plan is built
  is the owner's idea ("feel free to push back").
- PR order (2026-12-18): this PR, then optional values (Q2), then text
  conversions (Q4), then struct targets.
- Node structure: recommended to the owner, not yet confirmed: one `CastNode`
  per cast the query writes; `AssertPresentNode` stays separate.

## Scope

In: `x::T` and `x::?T` where, at every level of the value (each list level past
the enclosing context `K`, and the element), a value that may be null meets a
target that is optional there. That is Q2's alternative 1 as the rule for now:
every query it accepts means the same under all three alternatives, and the
annotation errors it gives where a `?` would be dropped are what PR B revisits.

Conversions added to the default type catalog, none implicit:
- `float -> int`: only without a fraction; infinity and NaN fail.
- `int -> text`: decimal digits, `-` for a negative number.
- `bool -> text`: `"true"` or `"false"`.

Out: dropping a `?` (Q2), conversions from text and `float -> text`,
`timestamp -> text` (Q4), struct targets.

## Language semantics (go into `docs/language/casts.md`)

Context: `K` is the enclosing context; the cast's *value* is the operand's
value per row of `K`, at depth `d = len(K)`.

1. Syntax. `x::T` and `x::?T` are postfix, like `!`, taking everything before
   them. The target is an atom (a name, a call such as `list(int)`, or a
   parenthesised expression) followed by any number of `?`. So
   `x::int?` is `x::(int?)`, `"1.0"::float::int` is `("1.0"::float)::int`,
   `mark::float + 1` is `(mark::float) + 1`, `-x::int` is `-(x::int)`.
   `x::int?? 0` is `(x::int) ?? 0` (the lexer takes `??`).
2. The target is evaluated while the plan is built. It must be a type, one
   value per row of `K` that does not depend on the row: built only from
   literals, type names and scalar functions of them (`list`, `?`). Otherwise an
   annotation error.
3. The target names the whole value's type: the same number of list levels as
   the value has past `K`. An element type of a struct: annotation error.
4. Each level, list or element, that may be null in the value must be optional
   in the target. `::?` makes the target's outermost level optional (`x::?T?`
   is `x::?T`). The target may make any level optional where the value's is not.
5. The element converts by the type catalog's conversion from the value's
   element type to the target's, or is kept when the two are the same
   primitive. No declared conversion: annotation error.
6. Per row of `K`: if the value holds an error value, the result is that error
   value (under `::?` too). Otherwise, if an element fails to convert, the
   result is an error value under `::` and null under `::?`. Otherwise the
   value converted; nulls stay null.
7. A keyless field takes the operand's name: `{mark::text}` is
   `{mark: mark::text}`.

## Implementation

### Parser (`grammar.lark`, `parser.py`, `ast.py`)
- `?base: ... | postfix "::" cast_target -> cast | postfix "::?" cast_target -> cast_if`
- `?cast_target: atom | cast_target "?" -> optional_type`.
  Check Lark reports no conflict; if it does, resolve the `?` after a target in
  favour of the target.
- `ast.Cast(operand, target, cast_if: bool)`: `cast_if` as the node names it.
- `implied_name`: `Cast(operand=...)` keeps the operand's name.
- `ast_format.py` prints it.

### Constant evaluation (`nql/planner/lqp/constant.py`, new)
`constant_value(node) -> Value | None`: the value of an LQP that does not depend
on any row: `LiteralNode` its value; `LiftNode` its producer's constant;
`FunctionNode` its signature applied to its arguments' constants (through
`attempt`, so an `ExecutionError` gives an `ErrorValue`); anything else `None`.
Only for scalars of `K` (no list literal etc.). The builder turns `None` into
`the cast's target is not a constant` and an `ErrorValue` into an annotation
error carrying its message.

### Builder (`Builder._visit_cast`)
1. Build the operand and the target in `scope`.
2. Target: `element_kind == TYPE`, else `the cast's target is not a type`;
   `constant_value`, as above; a `TypeValue`.
3. Walk the target's `ListKind` levels against `cardinality_of(operand)[d:]`:
   count mismatch -> `the cast's target has N list levels, but the value has M`.
   For each level and the element: value optional and target not (counting the
   `?` that `::?` adds at the outermost level) -> `'<target at that level>' is
   not optional, but the value may be null there`.
4. Element: struct -> `cannot cast a struct to <T>`; same primitive -> no
   conversion; else `type_catalog.conversion(source, target)` or
   `no conversion from <S> to <T>`.
5. Output type: the operand's cardinality, alignments kept, each axis past `d`
   optional where the target says; element the target's; with `::?`,
   `optional_at(..., d)`.
6. `CastNode(operand, conversion, cast_if, depth=d)`, spanned at the cast's text.
   Implicit casts (`Builder._cast`) get `depth = len(cardinality)`.

### `CastNode`
- `conversion: Conversion | None` (None: the element is kept, the cast only
  changes which levels are optional).
- `depth: int`: the level whose values convert as one; a failure replaces the
  value there. Implicit casts: the element's level.
- Invariants: `0 <= depth <= len(cardinality)`; drop the "cast_if comes with
  explicit casts" assert; conversion matches element kinds (or None and kinds
  equal); output keeps the operand's axes' alignments
  (`same_cardinality(..., optional=False)`); at every axis and the element,
  operand optional implies output optional; with `cast_if`, the output is
  optional at `depth`.
- Docstring rewritten for the above.

### Executor
`_apply_per_row(depth, convert_value, operand_value, skip_nulls_and_errors=True)`
where `convert_value(v)`: `first_error(v)` -> that error; else walk the
remaining list levels, nulls stay; apply the conversion (or keep) to each
element through `attempt`; on the first failure return the failure's error
value under `cast_if` false, `None` under `cast_if` true. Implicit casts
(depth = element level) behave exactly as today.

### Plan text and graph (Q5, recommended form; owner to confirm with the PR)
`cast` or `cast_if` `<operand> to <the output type's levels past depth>`, with
the `?` that `::?` adds at `depth` not written. Implicit casts print as today.
`plan_graph.py`: kind `cast` / `cast_if`, detail the same target text.

### Type catalog (`default_catalog.py`)
The three conversions above. Failure message `cannot cast 1.5 to int` (Q6
wording, recommended; owner to confirm).

### Tests
- `tests/queries.py`: a new family `explicit_casts` on `CASTS`, its snapshot test
  `tests/planner/snapshot/test_explicit_casts.py`. Queries below, with
  elements of different sizes and an empty list.
- Parser tests for the precedence cases (AST snapshots).
- `tests/planner/lqp/test_constant.py`; `tests/types/test_type_catalog.py` for
  the new conversions; `tests/exec/test_executor/` for whole-value failure
  (empty lists, null lists, error values, every depth).
- `test_lqp_nodes.py` for the new `CastNode` invariants.

### Docs and site
- `docs/language/casts.md`: rewrite to the semantics above, `status: partial`;
  what is planned: dropping a `?`, text conversions, struct targets.
- `docs/language/syntax-summary.md` row for casts.
- `docs/language/primitives.md` if it lists conversions (check).
- Web: tour example, Language page planned features, landing roadmap per
  `web/AGENTS.md`; `npm run test:update-snapshots`; screenshots for the owner.
- Direction doc is not edited.

## Example queries (casts catalog) and expected results

| Query | Result |
| --- | --- |
| `rows.mark::list(float)` | `[7.0, 8.0]` |
| `rows.(mark::float)` | `[7.0, 8.0]` |
| `rows.(mark::text)` | `["7", "8"]` |
| `rows.(mark::float?)` | `[7.0, 8.0]`, type `list(float?)` |
| `rows.mark::list(int)?` | `[7, 8]`, type `list(int)?` |
| `rows.mark::list(float?)` | `[7.0, 8.0]`, type `list(float?)` |
| `rows.(weight::int)` | raises `cannot cast 0.5 to int` |
| `rows.(weight::?int)` | `[null, null]` |
| `rows.weight::?list(int)` | `null` |
| `2.0::int` | `2` |
| `true::text` | `"true"` |
| `"1.0"::float::int` | annotation error `no conversion from text to float` |
| `rows.(bonus::float?)` | `[2.0, null]` |
| `rows.(bonus::?float)` | `[2.0, null]` |
| `rows.(bonus::float)` | annotation error `'float' is not optional, but the value may be null there` |
| `zs::list(float?)?` | `[1.0, null]` |
| `zs::?list(float?)` | `[1.0, null]` |
| `zn::list(float?)?` | `null` |
| `zs::list(float?)` | annotation error `'list(float?)' is not optional, but the value may be null there` |
| `ys::list(float)?` | `[1.0, 2.0]` |
| `xss::list(list(float))` | `[[1.0, 2.0], [3.0]]` |
| `xss::list(float)` | annotation error `the cast's target has 1 list level, but the value has 2` |
| `xss.(it::list(float))` | `[[1.0, 2.0], [3.0]]` |
| `rows.code::?int` | annotation error `the cast's target has 0 list levels, but the value has 1` |
| `rows::list(int)` | annotation error `cannot cast a struct to int` |
| `true::int` | annotation error `no conversion from bool to int` |
| `rows.(mark::mark)` | annotation error `the cast's target is not a type` |
| `rows.(mark::int??)` | parses as `(mark::int) ?? ...`: parse error |
| `rows[false].(weight::int)` | `[]` |
| `count(rows.(weight::int))` | `2` (each row's failure replaces one element) |
| `count(rows.weight::list(int))` | raises `cannot cast 0.5 to int` |
| `count(rows.(1 // (mark - 7))::?list(float))` | raises `division by zero` |
| `rows.{mark::text}` | `[{mark: "7"}, {mark: "8"}]` |
| `rows.(mark::float + 1)` | `[8.0, 9.0]` |
| `rows.(weight::?int ?? 0)` | `[0, 0]` |
| `[[0.5], [], [2.0]]::?list(list(int))` | `null` |
| `[[0.5], [], [2.0]].(it::?list(int))` | `[null, [], [2]]` |
