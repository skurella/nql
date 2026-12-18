# Plan: explicit casts between primitives (roadmap item 5)

Branch `explicit-casts`, stacked on `implicit-casts` (on `operator-signatures`
on `primitives-type-catalog`, #154). Worktree `scratchpad/wt-ec`, rebased onto
`origin/implicit-casts` at cb4db9e.

Design source: `docs/2026-12-05 type catalog and casts.md`, decisions 1-11
(settled). This plan covers decisions 3, 4, 5, 7 and 8, `::?`, error values for
failing casts, the exact text forms (the open question decided in this item),
docs, site and verification.

The owner's questions are in
`/tmp/claude-0/-home-user-nql/e36465d8-d410-5e09-9561-0da837531fd0/scratchpad/questions-ec.md`,
Q1-Q6, language questions first:

- Q1: does `::` on a list fail as a whole, and does an error value inside it
  fail the whole value?
- Q2: under `::?`, may a null below the top level meet a target that is not
  optional there?
- Q3: a proposed change to decision 7's wording: a list target may add `?`.
- Q4: the exact text forms.
- Q5: the plan text of `::?`.
- Q6: the wording of the error messages (implementation).

The plan is written for the recommended answer of each and says what changes
otherwise. Each section says whether it is **context**, a **recommendation**
(an implementation choice open to review), or depends on a **question**.

## 0. Sample data (context)

Every example uses the casts catalog of `python/tests/catalogs.py`, the sample
data of the design doc:

```
rows   : list(struct{name: text, mark: int, weight: float, bonus: int?, code: text})
rows   = [ {name: "Ann", mark: 7, weight: 0.5, bonus: 2,    code: "12"},
           {name: "Bob", mark: 8, weight: 1.5, bonus: null, code: "x"} ]
big    : int                      big = 9007199254740993
zs     : list(int?)?              zs  = [1, null]
zn     : list(int?)?              zn  = null
ys     : list(int)?               ys  = [1, 2]
xss    : list(list(int))          xss = [[1, 2], [3]]
posts  : list(struct{title: text, tags: list(text)})
posts  = [ {title: "p1", tags: ["x", "y"]}, {title: "p2", tags: ["y"]} ]
visits : list(struct{id: int, a: struct{b: struct{c: float?}?}?})
```

Results below follow the rules; none can be run yet, since `::` does not parse
on the branch. Results marked "on the branch" were run there.

## 1. Grammar and AST

**Grammar** (`python/nql/planner/grammar.lark`), the semi-structured
prototype's shape without its `struct{…}` alternative (casts to a struct are out
of scope; the semi-structured work adds it). A Fable reviewer compiled it with
Lark LALR: no conflicts, and every parse claimed below holds.

```
// Outside a body, `x[p]` filters the whole expression before it, `x!`
// asserts it is present and `x::T` casts it: `!` and the casts take
// everything before them, so `r.f!.g` is `(r.f)!.g` and `rows.bonus::float?`
// is `(rows.bonus)::float?`.
?base: postfix "!" -> assert_present
     | postfix "::" type_expr -> cast
     | postfix "::?" type_expr -> cast_if
     | base LSQB [binder] expression "]" -> bracket
     | atom

// A cast's target: a type name (`int`), a name applied to a type
// (`list(T)`), optional with a trailing `?`.
type_expr: type_base [QUESTION]
?type_base: IDENT -> named_type
          | IDENT "(" type_expr ")" -> applied_type
QUESTION: "?"
```

Consequences of decision 4 (context): `mark::float + 1` is `(mark::float) + 1`.
`-x::float` is `-(x::float)`, so `-0.0::text` is an annotation error (unary
`-` on text); write `(-0.0)::text`. `bonus!::float` is `(bonus!)::float`. A
step or bracket may follow a cast: `x::list(int)[it > 0]` filters the cast list,
and `x::int.f` reads a field of an int, an annotation error. Casts chain:
`"1.0"::float::int` is `1`.

The lexer takes the longest match, so `??` after a type is coalesce:
`rows.(bonus::float?? 0.0)` parses as `rows.((bonus::float) ?? 0.0)` and is an
annotation error (`bonus` is optional, `float` is not), while
`rows.(bonus::float? ?? 0.0)` and `rows.(bonus::?float ?? 0.0)` are both
`[2.0, 0.0]`. `::?` is one token, so `x:: ?int` is a parse error. The same
longest-match rule makes `x!=0` read `x != 0` today. This goes to the owner as
context (in the questions file), and the parser tests record it.

**AST** (`python/nql/planner/ast.py`). The type expressions are `Node`s with
spans, not `Expression`s:

- `TypeName(name: str)`;
- `AppliedType(name: str, argument: TypeExpr)`, for `name(argument)`. It is
  kept as written, with no check on the name: whether `list`, `int` or `foo`
  takes an argument is a fact of the type catalog and the language, which the
  builder checks, not the parser. This replaces the prototype's
  `ListTypeExpr`, whose parser raised a ParseError naming the type;
- `OptionalTypeExpr(inner: TypeExpr)`;
- `TypeExpr = TypeName | AppliedType | OptionalTypeExpr`;
- `Cast(operand: Expression, target: TypeExpr, cast_if: bool)`, added to
  `Expression`.

`implied_name` gets `case Cast(operand=operand)`, beside `AssertPresent` and
`Bracket`, so `{mark::text}` is `{mark: mark::text}` and `{bonus!::float}` is
`{bonus: bonus!::float}`. `_keeps_name` needs no case, because a cast never
sits in a dot's body.

**Parser** (`parser.py`): `cast`, `cast_if`, `type_expr` (wraps the base in
`OptionalTypeExpr` when `QUESTION` is there), `named_type` and `applied_type`.
The cast spans the whole `x::T`, as `!` spans `x!`.

**Other AST walkers.** `ast_format.py` writes `cast list(int)?` or
`cast_if int` (the target as written, through a `format_type_expr` helper) and
then the operand. `tooling/type_spans.py` walks the operand: a type expression
has no type of its own to hover, but the cast node does.

## 2. Type-name resolution

**`TypeCatalog.primitive(name: str) -> PrimitiveType | None`**
(`nql/types/catalog.py`) gives the primitive called `name`: `bool`, which the
language declares, or one the catalog declares. It gives None for every other
name, `list` and `struct` included. It is the one place a type name is looked
up.

**The written type** is a private builder record, resolved without the operand
so that the list-literal hook (section 8) can type `[]` from it. It has one
record per level:

```python
@dataclass(frozen=True)
class _WrittenLevel:
    """One level of a cast's target as written: a list level or the element."""
    optional: bool
    span: Span          # the type expression written for this level

@dataclass(frozen=True)
class _WrittenType:
    """A cast's target as the query writes it: its element, and its levels,
    the list levels outermost first and then the element."""
    element: PrimitiveType
    levels: tuple[_WrittenLevel, ...]
```

The flat shape fits targets made of lists of one primitive. When the
semi-structured work adds `struct{…}` targets, whose fields each have their own
levels, this record becomes a recursive one.

`_written_type(node: ast.TypeExpr) -> _WrittenType` works recursively:

- a `TypeName` resolves through `primitive`;
- `AppliedType("list", T)` adds a list level;
- `OptionalTypeExpr` sets the `?` of the level it wraps (`T??` cannot be
  written: `??` lexes as coalesce).

Messages (Q6 asks the owner to confirm the wordings):

| Written | Error | Span | Message |
| --- | --- | --- | --- |
| `x::date` | AnnotationError | `date` | `unknown type 'date'` |
| `x::foo(int)` | AnnotationError | `foo` | `unknown type 'foo'` |
| `x::int(float)` | AnnotationError | `int(float)` | `type 'int' takes no element type` |
| `x::list` | AnnotationError | `list` | `type 'list' needs an element type` |
| `x::struct`, `x::struct(int)` | UnsupportedError | the target | `casts to a struct are not supported yet` |

`struct` is a type (docs/types.md), and the semi-structured work adds struct
targets, so it is reported as unsupported, not as unknown. `x::struct{a: int}`
is a parse error until the grammar gains that alternative.

## 3. Builder checks (`_visit_cast`)

The builder visits the operand, resolves the target, then checks the list
levels, the conversion and the optional levels, in that order.
`depth = len(K)`: the cast converts the value per row of the enclosing context
`K` (decision 7: the target names the whole value's type).

```python
def _visit_cast(self, node: ast.Cast, scope: Scope) -> lqp.LQPNode:
    # The operand, one value per row of the context. (List literals add the
    # `[]` case before this: section 8.)
    operand = self.visit(node.operand, scope)
    depth = len(scope.context.cardinality)
    written = self._written_type(node.target)
    operand_type = operand.output_type

    # The target names the value's list levels (decision 7).
    list_levels = len(operand_type.cardinality) - depth
    if len(written.levels) - 1 != list_levels:
        raise AnnotationError(...)

    # The element converts: to itself, or by a declared conversion (decision 3).
    match operand_type.element:
        case StructType():
            raise AnnotationError(...)
        case PrimitiveType() as source if source == written.element:
            pass  # an identity cast
        case PrimitiveType() as source:
            if self._type_catalog.conversion(source, written.element) is None:
                raise AnnotationError(...)

    # A level of the value that may be null is optional in the target
    # (decision 5, at every level: Q2 and Q3). `::?` writes the `?` of the
    # level at `depth`.
    for level, written_level in enumerate(written.levels):
        if level == 0 and node.cast_if:
            continue
        if not is_optional_at(operand_type, depth + level):
            continue
        if not written_level.optional:
            raise AnnotationError(...)

    return lqp.CastNode(output_type=..., operand=operand, target=...,
                        cast_if=node.cast_if, depth=depth)
```

The output keeps the operand's alignments. The axes before `depth` keep the
operand's `?`. From `depth` on, each level takes the written `?`, and under
`::?` the level at `depth` is optional. Under `::?`, the `?` written at `depth`
is dropped from the record the node keeps, so `x::?int?` builds the same node
as `x::?int` (decision 4: they mean the same). `target` is
`NqlType(written.element, optional=...)`: the written element `?`, except that
under `::?` with no list level it is dropped as above.

Messages (Q6 asks the owner to confirm the wordings; they state the fact, per
AGENTS.md, without the design doc's "write `bonus!::float`" hints):

| Query | Span | Message |
| --- | --- | --- |
| `zs::float?` | target | `the cast's target has 0 list levels, but the value has 1` |
| `xss::list(float)` | target | `the cast's target has 1 list level, but the value has 2` |
| `rows.code::?int` | target | `the cast's target has 0 list levels, but the value has 1` |
| `rows::list(int)` | cast | `cannot cast a struct to int` |
| `true::int` | cast | `no conversion from bool to int` |
| `rows.(bonus::float)` | `float` | `'float' is not optional, but the value may be null there` |
| `zs::list(float?)` | `list(float?)` | `'list(float?)' is not optional, but the value may be null there` |
| `rows.bonus::list(float)` | `float` | `'float' is not optional, but the value may be null there` |
| `rows.bonus::?list(float)` | `float` | `'float' is not optional, but the value may be null there` (Q2, recommended answer) |

Accepted (context, from decisions 3, 4, 5 and 7):

- `x::T?` and `x::?T` accept an optional value.
- An identity cast is allowed, because decision 3's table says "itself":
  `mark::int`, `mark::int?`, `zs::list(int?)?`, and `x::?int` on an int.
- With Q3's recommended answer, the target may add `?` on any level. Under
  decision 7's current wording, a list target's `?` must match the value's
  exactly (Q3 shows both).

## 4. CastNode

**Fields** (`nql/planner/lqp/__init__.py`):

- `operand`;
- `target`: one element, cardinality `()`, a primitive;
- `cast_if`;
- a new **`depth: int`**: the value `depth` levels in, one per row of the first
  `depth` axes, converts as one. The name and meaning are `AssertPresentNode`'s
  `depth`, so one fact keeps one name.

The design doc has item 5 add only "the level at which `::?` gives null"; with
Q1's recommended answer, `depth` also tells where `::` puts its error value
(Q1 says so). An explicit cast has `depth = len(K)`. An implicit cast has
`depth` = the operand's cardinality length: each element on its own, so its
behaviour is unchanged.

**Behaviour** (Q1 and Q2, recommended answers). The value at each row of the
first `depth` axes is converted level by level to the target:

- a null at a level the output admits stays null;
- if a conversion fails, the value at `depth` is null under `cast_if`, and an
  error value otherwise;
- if the value holds an error value from earlier, the value at `depth` is that
  error, under `cast_if` too. Q1 asks this: it is observable, since `count`
  otherwise counts such a list;
- a null list before `depth` gives null, as at any pointwise node.

Which of several errors reaches the result is the implementation's choice. For
an implicit cast, the value at `depth` is one element, so all of this is
today's per-element behaviour.

**Invariants** (`__post_init__`, replacing today's, including its
`assert not self.cast_if`):

- `0 <= depth <=` the operand's cardinality length;
- `target.cardinality == ()`, and the target and operand elements are
  primitives;
- the output alignments are the operand's, axis by axis, and the axes before
  `depth` keep the operand's `?`;
- every level that is optional in the operand, from `depth` on, is optional in
  the output;
- with `cast_if`, the output is optional at `depth`;
- the output element is the target's element, optional where the target is, or
  under `cast_if` when `depth` is the element level.

The node does not know the type catalog: the builder checks that the
conversion exists, and the executor asserts it.

**Identity casts** (**recommendation**, implementation; the coordinator's
note). An explicit cast always builds a `CastNode`, identity included. The
reasons:

- the cast can still change the type: `mark::int?`, `x::?int`, a `?` added on
  a list level (Q3), and `[]::list(int)`;
- the builder builds the literal form, with no shortcut.

`Conversion` keeps forbidding source == target: an identity is not something a
type catalog declares. The builder accepts the same element without a
conversion (its own branch in the pseudocode), and the executor converts the
same element by returning it. Two alternatives were rejected:

- no node when the types are equal: two paths in the builder, and `[]` needs a
  node anyway;
- an identity `Conversion` per primitive: every catalog would declare what
  every catalog must have, and `implicit_conversion` would have to skip it.

`_implicit_cast` passes `depth=len(operand cardinality)`. No plan of an
existing query changes.

## 5. Executor

`case lqp.CastNode(...)` in `exec/executor.py` becomes
`_apply_per_row(depth, convert_value, operand_value)`. `convert_value` walks
the remaining levels against the output type:

- null where the output admits it;
- a list element by element;
- an element through `attempt(lambda: apply(value))`.

It reports a failure up to `depth`, where it becomes null (`cast_if`) or the
error value; an error value found inside becomes the value at `depth`. `apply`
is the declared conversion's, or the identity. The error value's message is
the conversion's (section 6) and names the element that failed, even when the
whole list fails: `cannot cast "x" to int`.

Implicit casts move from `per_element` to this walk, which rewrites executor
code. Per AGENTS.md, `tests/exec/test_executor/test_cast.py` therefore compares
the old evaluation (`per_element(conversion.apply)`) with the new one for
implicit casts, over generated inputs: every depth from 0 to 3, every
combination of optional axes and elements, empty lists, null lists and
elements, and error values at each level.

## 6. The conversion table and the exact text forms

The default type catalog (`nql/types/default_catalog.py`) declares decision 3's
conversions. Each has `implicit=False`, except `int -> float`:

| Conversion | Implementation |
| --- | --- |
| `int -> float` | unchanged: `float(value)`; an int beyond a float's range raises Python's OverflowError, whose message stays `operand or result too large for a float` (an implicit cast's message must not change) |
| `int -> text` | `str(value)`: `-3` is `"-3"` |
| `float -> int` | `int(value)` when `value.is_integer()`, otherwise `cannot cast 1.5 to int`; infinity and NaN fail the same way |
| `float -> text` | Q4 (f); infinity and NaN fail |
| `text -> int` | Q4 (a) |
| `text -> float` | Q4 (b); text beyond a float's range (`"1e400"`) fails |
| `text -> bool` | Q4 (c) |
| `text -> timestamp` | Q4 (d), (e) |
| `bool -> text` | `"true"` or `"false"` |
| `timestamp -> text` | Q4 (e) |

A failing conversion raises `ExecutionError(f"cannot cast {value} to
{target}")`, with the value written as an NQL literal (text double-quoted,
floats by `repr`). `attempt` turns it into an error value.

Text is matched with full-match regular expressions, digits ASCII-only
(`re.ASCII`). Python's `int()` and `float()` alone would accept `"1_000"`,
`"inf"` and non-ASCII digits. The spaces that decision 3 ignores around a
number are ASCII whitespace (Q4 (h), recommended): space, tab, line feed,
carriage return, form feed and vertical tab. NQL's grammar ignores Python's
`\s` between tokens, which also matches Unicode whitespace; Q4 (h) shows the
difference.

## 7. Display

**LQP text** (`planner/lqp/format.py`): Q5. Recommended: write `cast_if` for a
cast with `cast_if`, and the target as the query writes it, with the list
levels past `depth`, as the prototype's plan text does:

```
%2 = cast_if %1 to list(int) : int @ (A?,)
```

One helper, `cast_target_text(node: lqp.CastNode) -> str`, writes the target
from `target` and the output's axes past `depth`. It leaves out the `?` that
`cast_if` adds at `depth`, so `x::?int` and `x::?int?` both print `to int`. The
plan text and the plan graph both use it. Implicit casts keep their lines.

**Plan graph** (`tooling/plan_graph.py`): `kind` stays `"cast"`, `detail` is
`cast_target_text(node)`, and the entry gains the raw facts `cast_if: bool`
and `depth: int`, as a lift carries `zip_depth` and an assert_present `depth`.

**Playground** (`web/`):

- `PlanGraphNode` in `lib/types.ts` gains `cast_if?: boolean` and
  `depth?: number`;
- `PlanGraph.tsx` shows the kind as `cast_if` when `cast_if` is true, and
  `kind-cast` keeps its colour;
- hover types come through `type_spans`;
- screenshots of a `::?` node and its hover go to the owner (Q5).

**Highlighting** (`web/lib/nqlLanguage.ts`). Today `::?` makes the `?` an
invalid token, and `list(float?)` highlights `float` as a name. The fix:
`::?` is an operator that starts a cast type, and the whole target is
`castType` (the name, the parentheses after `list` tracked by a nesting count,
and each `?`). New cases in `tests/highlighting.test.mjs`: `x::?int`,
`zs::list(float?)?`, `{mark::text}` and `x::int? ?? 0`.

## 8. Hook for list literals (context, not implemented here)

The list-literal session adds `[]::list(int)` after this merges. It goes in the
first block of `_visit_cast`, before the operand is visited:

```python
match node.operand:
    case ast.ListLiteral(elements=[]):
        # `[]` has no type of its own: the written target gives it one, with
        # a fresh alignment per list level (decision 9).
        ...
```

It needs two things this plan provides: `_written_type`, which resolves the
target without the operand (section 2), and identity casts as nodes
(section 4). `[]::int` then gives the list-levels message.

## 9. Tests

- **`tests/planner/test_parser.py`**:
  - `test_parse_casts` (AST snapshots): `mark::float`, `mark::float + 1`,
    `-x::float`, `(-0.0)::text`, `rows.bonus::float?`, `bonus!::float`,
    `x::?int`, `x::?int?`, `zs::list(float?)?`, `xss::list(list(float))`,
    `x::foo(int)`, `x::list(int)[it > 0]`, `x::int? ?? 0`, `x::int?? 0`,
    `"1.0"::float::int`;
  - `test_parse_error` gains `x::`, `x::list()` and `x:: ?int`.
- **`tests/planner/lqp/test_keyless_fields.py`**: `{mark::text}`,
  `{bonus!::float}`, and `{rows.code::?list(int)}`, which implies no name.
- **`tests/planner/lqp/test_lqp_nodes.py`**: one failing construction per new
  CastNode invariant.
- **`tests/types/test_type_catalog.py`**:
  - `primitive`: each declared name, `bool`, `list`, `struct` and an unknown
    name;
  - every conversion of decision 3, and every row of Q4's tables, accepted and
    rejected.
- **`tests/exec/test_executor/test_cast.py`**:
  - `depth` and `cast_if` on lists of different sizes, an empty one included;
  - null lists and elements at and past `depth`;
  - an error value inside the value;
  - identity casts;
  - the old-versus-new comparison of section 5.
- **Query corpus**: a new family `EXPLICIT_CAST_QUERIES` on the casts catalog,
  with snapshot test `tests/planner/snapshot/test_explicit_casts.py`, so that
  `test_casts.ambr` stays readable. It holds every example in decisions 3, 5
  and 7, in `docs/types.md` and `docs/query-language.md` as rewritten, in the
  questions file (Q1-Q6, both columns), and the errors of sections 2 and 3.
  The examples that need #135 snapshot `steps on an optional value are not
  supported yet` until it lands:

  | Example | Needs #135 |
  | --- | --- |
  | `zs.(it::float?)` (decision 7) | yes: a step on the optional list `zs` |
  | `ys.(it::float)` | yes |
  | `visits.(it.a.b.c::?int)` | yes |
  | `rows.(bonus::float?)`, `rows.(code::?int)`, `zs::list(float?)?`, `zs!::list(float?)`, `rows.code::?list(int)`, `xss::list(list(float))` | no |

- **Playground snapshot**: `npm run test:update-snapshots` in `web/`, since it
  covers every query in `tests/queries.py`.

## 10. Docs

Edits are minimal: only statements the change makes false or newly true.

- **`docs/types.md`**:
  - a new subsection **Casts** under "Current type rules": the syntax, the
    default type catalog's conversion table with the text forms, the
    whole-value target with examples, `::?`, and failures as error values;
  - "Values also come from catalog fields, and operators…" adds casts;
  - the closing paragraph's "A cast to `T?` gives null for a null value, per
    element over a list … `ys::date?` has type `list(date?)?`" is reversed by
    decision 7: it becomes "`ys::list(float)?` has type `list(float)?`";
  - "An optional value comes from … a cast to `T?`" adds `x::?T`;
  - the precedence sentence about `!` names `::` and `::?` too.
- **`docs/query-language.md`**:
  - "Casts and optional types" is rewritten with real types, since `date` does
    not exist: `mark::float`, `bonus::float?`, `bonus::float` (an error),
    `bonus!::float`, `code::?int`;
  - "Propagation" mentions `::?`;
  - the Syntax Summary gains rows for `expr::type` and `expr::?type`;
  - precedence row 1 adds `::` and `::?`;
  - the list of keyless fields adds a cast;
  - Part II "4. Type Casts" is rewritten without `date`.
- **`docs/lqp.md`** "Casts" bullet and **`docs/cardinality.md`**'s operator
  survey row: `depth` and `cast_if`.
- **The design doc**:
  - the Cast node section and roadmap item 5 say what landed;
  - decision 7's wording follows Q3, and the decisions record Q1 and Q2;
  - "Exact text forms" moves to Decisions with the owner's answers.

## 11. Site (`web/AGENTS.md`: a new language capability reaches the site)

**Tour** (`lib/tourExamples.json`, with the prose in
`components/LanguageTour.tsx`): a new step `casts`, "Casts", after "Optional
values". Its queries run on the playground's catalog:

- `customers.{name, id::text}`: Alice's `id` is `"1"`, and the field takes the
  name `id`;
- `flatten(customers.orders.items).{name, whole: price::?int}`: `whole` is 79,
  null (Cable, 9.50), 129, 349, 49, 79;
- `flatten(customers.orders.items).quantity::list(float)`:
  `[1.0, 2.0, 1.0, 1.0, 1.0, 2.0]`.

Draft prose: "`x::T` converts a value to type `T`, and fails where it does not
convert; `x::?T` gives null there instead. A cast names the type of the whole
value, so a list is cast to a list type, `list(float)`. An integer becomes a
float without a cast wherever an operator needs one." The tour's schema writes
lists as `[]`; that is a follow-up (section 13), not changed here.

**Language page, planned features**: no entry mentions casts, so nothing is
removed. The PR says so, since the rule names the page.

**Landing roadmap** (`components/LandingPage.tsx`):

- a Done row "Casts": `x::T`, `x::?T`, `int` to `float` where an operator
  needs it;
- the semi-structured row's "type casting" becomes "casts of dynamic values".

**Checks**: tour queries are run by `stage-assets` and must run; the others are
run by `npm test`.

**Screenshots**, before (`origin/main`, in the main checkout) and after, at the
same viewport: the tour's new step, the landing roadmap, the playground plan
graph with a `cast_if` node, and the editor highlighting
`rows.code::?list(int)`.

## 12. Verification

- The pre-commit chain from `python/` (ruff, format, pyright, pytest).
- In `web/`: `npm run test:update-snapshots`, `npm test` and
  `npm run typecheck`.
- **querydiff**, against `origin/implicit-casts`: the parent branch. Against
  `origin/main`, the implicit-cast differences would show too.
  - The generator over the casts catalog gains `e::T`, `e::T?` and `e::?T`, for
    generated numeric expressions at top level and inside `rows.(…)`, with `T`
    among `int`, `float` and `text`.
  - It also gains the text fields `code` and `name`, and optional operands
    (`bonus`, `bonus!`, `zs`, `zn`, `zs!`).
  - List operands get list targets: `rows.mark::list(float)`,
    `zs::list(float?)?`, `xss::list(list(float))`, `rows.code::?list(int)`,
    and list operands that hold error values. Deliberately wrong level counts
    and missing `?` are included.
  - The report shows that no corpus query, and no generated query without a
    cast, differs. Every generated cast query moves from a parse error to a
    result, an annotation error or an execution error, with the count of each.
- **A property test** over the generated cast queries, in
  `tests/exec/test_executor/test_cast.py` (Q1's recommended answer). Where
  both `e::T` and `e::?T` pass the annotation checks: at a row whose value
  holds no error value, `e::T` is an error value exactly where `e::?T` is
  null; everywhere else the two results are equal.
- **The old-versus-new comparison** of section 5.
- **Reviews** per AGENTS.md: a Fable reviewer on this plan after the owner's
  answers, and on the implementation before the PR.

## 13. Follow-ups (tracked in the session, not in code)

- The site's schema trees write a list as `[]`, while a cast writes `list(T)`
  (decision 8). Bring this to the owner when the PR is up.
- `[]::list(int)` belongs to the list-literal session (section 8).

## 14. Before implementing (main changed after this plan was written)

- #161 added `nql/types/walk.py` (`walk.type(nql_type, leave, *, enter)`).
  Any new recursion through one NqlType's struct fields (for example a cast
  whose target has struct fields, or its display) uses `walk.type`.
- Rebase `wt-ec` onto `origin/implicit-casts` (834e888 or later), which now
  carries #159 and #160.
- #159 changed the precedence. Tightest first, it is now: steps, unary `-`,
  `* / // %`, `+ -`, `??`, comparison, `not`, `and`, `or`, `|`. Re-check
  section 1's grammar and its parse claims against the new grammar:
  - `::` and `::?` stay with `!` at step precedence, so `mark::float + 1` and
    `-x::float` read as before;
  - the `??`-after-a-type table in the questions file is unaffected (`??` is a
    token either way), but re-run it;
  - `x::int? ?? 0 > 5` now reads `((x::int?) ?? 0) > 5`, which needs a new
    parser test.
- #160 moved the type modules. Import paths in sections 2-5 change:
  `nql.types.element` holds the element names and `nql.types.type` holds
  `NqlType` and its helpers. `TypeCatalog.primitive` and the CastNode
  invariants use those modules.
