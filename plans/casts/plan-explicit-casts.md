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

## Split

Owner, 2026-12-18, on executing the target: "It can be its own PR, but let's
do all in one (small scope but all machinery we need) and split things off if
it's large." So one PR; the `CastNode` refactor below is split off first only
if the PR grows large.

(Review round 1, finding 4:)

- **PR A0, refactor: `CastNode` converts the value at its `depth`.** `CastNode`
  gains `depth`; implicit casts get `depth = len(cardinality)`; the executor
  converts the value at `depth` as one (below), which for the element's level is
  today's behaviour. No output changes: compared with
  `tools/querydiff.py compare origin/main` and the playground outputs of every
  query in `python/tests` and the web example files, on `origin/main` and the
  branch. Plan text unchanged.
- **PR A, behaviour: explicit casts that never drop a `?`.** Everything else
  below. Reports `querydiff compare origin/main` (before/after) and extends the
  casts-catalog generator with `::` and `::?` on optional and list operands, at
  top level and inside projections.

## Scope

In: `x::T` and `x::?T` where, at every level of the value (each list level past
the enclosing context `K`, and the element), a value that may be null meets a
target that is optional there. That is Q2's alternative 1 as the rule for now:
every query it accepts means the same under all three alternatives, and the
annotation errors it gives where a `?` would be dropped are what PR B revisits.

Conversions added to the default type catalog, none implicit:
- `float -> int`: only without a fraction; infinity and NaN fail, checked with
  `math.isfinite` before `int()` (`int(nan)` raises `ValueError`, which
  `attempt` does not catch).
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
2. The target is any expression that reads no data (owner, 2026-12-18:
   "Alternative 2 is surely the way to go. We need to be able to execute a
   sub-LQP during planning to get the type we need for the cast."). It is
   evaluated while the plan is built, and must give one value of type `type`
   per row of `K`. Accepted: `{t: float, v: 1::t}`, `float | 1::it`,
   `rows.{t: float, v: mark::t}`, `{t: float}.(1::t)`, `1::single([float])`.
   It must not depend on the row of `K`. Rejected: `[int, float].(1::it)` and
   `[int].(1::it)` (`the cast's target depends on its row`),
   `rows.(mark::single(rows.(float)))` (`the cast's target reads data`). A field
   named like a type shadows it, as any name does: `{int: 1}.(2.0::int)` is
   `the cast's target is not a type`. The `type` namespace (`type.int`) is
   recorded as planned in `casts.md`.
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
  The `?` after a target is a shift/reduce conflict that Lark resolves as shift
  (the target's `?`), the wanted reading; parser tests pin it: `x::int? ?` is
  `x::((int?)?)`, `x::int??0` a coalesce, `x:: ?int` a parse error, `x::y.z` is
  `(x::y).z`, `{a::int}` and `f(a::int)` are casts, `-1::text` is `-(1::text)`.
- `ast.Cast(operand, target, cast_if: bool)`: `cast_if` as the node names it.
- `implied_name`: `Cast(operand=...)` keeps the operand's name.
- `ast_format.py` prints it.

### Executing the target while building (`nql/planner/lqp/target.py`, new)
Review round 2 prototyped this (variant B, 47 targets).
`type_of_target(target_lqp, scope, catalog) -> TypeValue`, raising
`AnnotationError`:
1. The target's cardinality is `K`'s, alignments included, its element kind
   `type` and not optional; else `the cast's target is not a type`.
2. Row sources: the inputs of the scope's contexts that add an axis to `K`
   (from `Scope.records`: each context whose depth exceeds the previous one's),
   and the input of every `InputFrame` pushed in such a context (review round
   3: `group`'s `into:` reads its rows through the group's `value`, not the
   context's input). A row source that is itself a scan gives `depends on its
   row` (`rows.(1::(mark.(float)))`, `[1, 2].(1::(it.(float)))`: known
   over-rejections).
3. Walk the target's LQP (through `lqp/visitor.py`'s slots). A `LiftNode`'s
   donor is recorded, with the deepest lift's `depth`, and not followed: a lift
   reads only its donor's lengths. Reaching a row source other than as a donor:
   `the cast's target depends on its row` (`[int, float].(1::it)`,
   `rows.(mark::mark)` is caught earlier as not a type). Reaching a `ScanNode`:
   `the cast's target reads data`.
4. Stand-ins: each recorded donor that the walk did not also reach as a value
   is given, in the executor's memo before execution, nested one-element lists
   `depth` levels deep around an error value (never read: step 3). A donor
   also reached as a value is executed like any node.
5. Execute with the ordinary `Executor`, its memo pre-seeded
   (`Executor(catalog, known={...})`, a new keyword argument). Unwrap `len(K)`
   levels of one-element lists; an unwrap that fails is `the cast's target
   depends on its row`. An error value: annotation error with its
   message (`1::list(int? ?)` -> `type 'int?' is already optional`).
So the target means what it means anywhere; `K` stands in as one row that the
target cannot read. Known over-rejection, accepted for now:
`[int, float] | ts => ts.(1::single([float][count(ts) > 1]))`.
Language point to tell the owner: a target that names the row of `K` is an
error even where every row gives the same type (`[int].(1::it)`).

### Builder (`Builder._visit_cast`)
1. Build the operand and the target in `scope`.
2. Target: `type_of_target`, as above.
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
- Invariants: `0 <= depth <= len(cardinality)`; the first `depth` axes equal
  the operand's, `optional` included; drop the "cast_if comes with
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

### Plan text and graph (Q5: show the owner both forms, with and without `depth` printed; the recommended form spells a type twice, `cast %0 to list(float?)? : float? @ (A?,)`)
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
- `tests/planner/lqp/test_target.py`; `tests/types/test_type_catalog.py` for
  the new conversions; `tests/exec/test_executor/` for whole-value failure
  (empty lists, null lists, error values, every depth).
- `test_lqp_nodes.py` for the new `CastNode` invariants.

### Tooling and web files
- `nql/tooling/type_spans.py`: a `Cast` case.
- `nql/tooling/plan_graph.py`: kind `cast`, exporting raw `cast_if` and `depth`.
- `web/lib/nqlLanguage.ts`: highlight `::?` and `list(…)` targets as types.
- `tests/planner/lqp/test_lqp_nodes.py`: drop the `cast_if_before_explicit_casts`
  case; add the new invariants (one: the element is a primitive).
- Check `tests/type_checked_executor.py` and
  `tests/exec/test_executor/raw_executor.py` against `Executor(known=…)`.

### Docs and site
- `docs/README.md`: the Casts row's summary.
- `docs/language/precedence.md`: `::` and `::?` with `!` and `?`.
- `docs/language/group.md`: "Not implemented yet: Grouping by a cast" goes; its
  example's `date` is rewritten.
- `AGENTS.md` Architecture: the LQP builder executes a cast's target.
- `casts.md`: `x::type.int` would parse as `(x::type).int`; the planned `type`
  namespace is written `x::(type.int)`.
- `casts.md` examples use `date`, which does not exist: rewrite on the casts
  catalog. Planned section records the `type` namespace (owner, 2026-12-12).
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
| `[[0.5], [1.0][false], [2.0]]::?list(list(int))` | `null` |
| `[[0.5], [1.0][false], [2.0]].(it::?list(int))` | `[null, [], [2]]` |
| `[]::list(int)` | annotation error `'[]' has no element type` (operand built first; the typed empty list is a later follow-up) |
| `rows.((weight * mark)::?int)` | `[null, 12]` |
| `(rows.(weight * mark))::?list(int)` | `null` |
| `rows.((weight * 2)::int)` | `[1, 3]` |
| `(-7)::text` | `"-7"` |
| `-1::text` | annotation error (`-` of a text) |
| `(1e308 * 10.0)::?int` | `null` |
| `zs.(it::float?)` | `[1.0, null]` |
| `zn.(it::float?)` | `null` |
| `zs::?list(float)` | annotation error `'float' is not optional, but the value may be null there` |
| `rows.(big::float)` | `[9007199254740992.0, 9007199254740992.0]` |
| `rows.(xss::list(list(float)))` | `[[[1.0, 2.0], [3.0]], [[1.0, 2.0], [3.0]]]` |
| `xss.(it.(it::float))` | `[[1.0, 2.0], [3.0]]` |
| `posts.(tags.(it::text))` | `[["x", "y"], ["y"]]` |
| `rows.(mark::int)` | `[7, 8]` |
| `rows.(mark::float::int::text)` | `["7", "8"]` |
| `rows[mark::float > 7.5]` | Bob's row |
| `group(rows, by: {k: mark::text})` | two groups, `"7"` and `"8"` |
| `rows.mark | it::list(float)` | `[7.0, 8.0]` |
| `(rows.(1 // (mark - 7)))::list(int)?` | raises `division by zero` |
| `{t: float, v: 1::t}` | `{t: float, v: 1.0}` |
| `{t: float}.(1::t)` | `1.0` |
| `1::single([float])` | `1.0` |
| `rows.(1::single([float]))` | `[1.0, 1.0]` |
| `rows.({t: float}.(mark::t))` | `[7.0, 8.0]` |
| `[int, float].(1::it)` | annotation error `the cast's target depends on its row` |
| `[int].(1::it)` | annotation error `the cast's target depends on its row` |
| `[1, 2].(it::float)` | `[1.0, 2.0]` |
| `[1, 2].(float \| t => rows.(mark::t))` | `[[7.0, 8.0], [7.0, 8.0]]` |
| `rows.(1::single([float][count([1, 2].(float)) > 1]))` | `[1.0, 1.0]` |
| `rows.(bonus!::float)` | raises `'!' found null` |
| `rows.bonus!::list(float)` | raises `'!' found null` (`rows.bonus!` asserts each element) |
| `rows.(bonus.(it::float))` | `[2.0, null]` |
| `int::text` | annotation error `no conversion from type to text` |
| `rows.(mark::?int!)` | `[7, 8]` |
| `1::int?` as a value of type `type`: `1::(int?)` | `1`, type `int?` |
| `rows.(mark::single(rows.(float)))` | annotation error `the cast's target reads data` |
| `rows[false].(mark::float)` | `[]` |
| `{int: 1}.(2.0::int)` | annotation error `the cast's target is not a type` |
| `1::list(int? ?)` | annotation error `type 'int?' is already optional` |

## Owner decisions during implementation

- 2026-12-18, plan display: "`cast?` in the plan display, no `depth`." The
  text plan and the graph label print `cast?` for a cast with `cast_if`;
  `depth` is not printed (it equals the cardinality minus the target's list
  levels). The node field stays `cast_if`; the graph export keeps kind `cast`
  with raw `cast_if` and `depth`, and the playground derives the label.
- 2026-12-21, Q2 (a null where the target has no `?`): "Go with a null
  failing like a failed conversion." A level (a list level or the element)
  that may be null in the value and has no `?` in the target is no annotation
  error: a null there fails the whole value under `::`, and makes it null
  under `::?`. `rows.(bonus::float)` raises on Bob's row; `zs::?list(float)`
  is null. Replaces the direction doc's decision 3 ("write `!` first").
- 2026-12-21, plan text: the target prints with its `?`: `cast? %1 to int?`
  (the owner: "If the target type is `int?`, how can you possibly write `int`
  and not `int?`?").
- 2026-12-23, plan display of a cast's target: in the language's type
  notation, with a struct written `struct(a: int)` (owner: "OK" to
  `struct(…)` over `{…}`; `struct{…}` is not kept). The `!` cast's
  playground display (`cast <target>`) was shown in screenshots.
- 2026-12-26, error values held in a cast's value (owner: "ok" to (b)): a
  cast fails on an error value only where it reads it: an element it
  converts, or a level that may be null in the value and has no `?` in the
  target. The whole value is then that error value, under `::?` too, also
  when another part fails to convert or is null. Elsewhere the error value
  is kept. `!` follows the same rule, so it needs no handling of its own.
  Supersedes point 6 where it says any held error value fails the value.
