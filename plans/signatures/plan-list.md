# Plan: `list(T)`, a scalar function on types (branch `list-type-function`)

Base: branch `function-arguments-in-parentheses` (stacked on the three
refactors: parameter records, one argument binding and one `Call`, scalar
functions of any number of arguments; plan text `function + (%2, %3)`).

## Owner decisions (settled)

- Types are values (`int`, `int?`; postfix `?` is a scalar function on
  `type`, an error on a type already optional). `list` and `struct` are
  ordinary scalar functions taking type values and giving a type value,
  built as `FunctionNode`s; no dedicated LQP nodes.
- A struct type is written only `struct(name: text)`; `list(T)` likewise.
  (`struct` is a later branch.)
- The language tour and site changes wait until explicit casts, as for
  types as values (owner: "Skip the language tour changes - like you said,
  not useful until we have explicit casts").
- Plan text: `function list (%0)`.

## Change

1. `TypeValue` (python/nql/values.py) can be a list type:
   ```python
   @dataclass(frozen=True)
   class ListKind:
       """The kind of a list type as a value: the type of its items."""
       item: TypeValue

   @dataclass(frozen=True)
   class TypeValue:
       kind: PrimitiveType | ListKind
       optional: bool = field(kw_only=True)
   ```
   `item` is `ListType`'s name for the same fact. `str()` gives the type as a
   query writes it: `list(int)`, `list(int?)?`, `list(list(text))`. Every
   reader of `TypeValue.kind` (grep) handles the new kind with `match`.
2. `list` in the default catalog (python/nql/functions/default_catalog.py):
   one signature, one parameter `item` of type `type` passed by position,
   result `type`, kernel giving `TypeValue(ListKind(item), optional=False)`,
   `takes_null_and_error_elements=False`. `?` works on it unchanged:
   `list(int)?`, and `(list(int)?)?` is the execution error "type
   'list(int)?' is already optional".
3. Error texts of a scalar function called by name. Today
   `ScalarFunction.build` words every error as an operator's: `list(3)`
   would say `unary 'list' not supported for this type`. The text follows
   how the query writes the call: an operator keeps today's texts (`unary
   '-' …`, `operator '+' …`); a call by name says `function 'list' not
   supported for this type` (one argument) / `… for these types`, and
   likewise for "is ambiguous" and the two-lists error (`function 'f'
   cannot be applied between two lists; …`). The builder, which knows the
   AST, gives the call this description (e.g. a `Call` property naming the
   callee as written: `operator '+'`, `unary '-'`, `function 'list'`). No
   existing query's text changes (only test catalogs call scalar functions
   by name: tests/planner/lqp/test_annotator.py, tests/functions/
   test_declarations.py — their expected texts change where they call by
   name; list each in the report).
4. Grammar/scope: `list` is in `RESERVED_NAMES` (python/nql/types/
   catalog.py), so it is not a name in scope; a call `list(int)` resolves
   through the function catalog. Check `list` as a bare name still gives
   today's error, and that a field called `list` in a schema does not break
   the call (or say what happens).
5. Tests: add queries to the type-values family in python/tests/queries.py
   (`list(int)`, `list(int?)`, `list(int)?`, `list(list(text?))?`,
   `(list(int)?)?`, `list(3)`, `list()`, `list(int, int)`, `list(item:
   int)`, `[int, text].(list(it))`, `{t: list(int), n: 1}.n`,
   `{t: (list(int)?)?, n: 1}.n`); unit tests for `TypeValue`'s text
   (tests/test_values.py) and `to_json_value`. Snapshots updated
   (`--snapshot-update`, never with -n/-k), web playground snapshot updated
   (`npm run test:update-snapshots` in web/).
6. Docs: docs/language/primitives.md "Types as values": `list(T)` gives the
   list type; examples. Any other page that says a type value is only a
   primitive. Minimal edits; no docs/directions.
7. Web: web/lib/nqlCompilerClient.ts and web/lib/types.ts already show a
   type value by its text; check the playground shows `list(int)` as a
   result and hover type `type`. Highlighting (web/lib/nqlLanguage.ts): how
   is `list` highlighted today? Leave as is unless it is wrong for a call.

## Verification

Full Python chain; web `npm test`; `tools/querydiff.py compare
function-arguments-in-parentheses` — differences only in queries that call
`list` (account for each kind of difference).

## Revisions after plan review round 1

- **Error texts (step 3), simpler design:** `Call` states how the query
  writes the callee, as a fact, not prose: e.g. an enum `Callee.OPERATOR` /
  `Callee.FUNCTION` (or a better name matching existing code), set at the
  three `_call` sites in builder.py (binary, unary — postfix `?` arrives as
  a UnaryExpr — and a call by name). `ScalarFunction.build` keeps all
  wording in one `match`: operator texts unchanged (`unary '-' …` for one
  argument, `operator '+' …` otherwise); a call by name says `function
  'list' not supported for this type` / `… these types`, `function 'f' is
  ambiguous for …`, `function 'f' cannot be applied between two lists;
  write it inside a value projection, e.g. items.(count * price)` (hint kept
  as is). Rewrite the stale comment "as every scalar function is one". Do
  not derive the kind from the function's name (`not`, `and` are
  identifiers).
- **Docs:** docs/language/functions.md says "Scalar functions: there is none
  yet" and mentions "a future `round(x)`": update minimally (list is the
  first scalar function called by name). primitives.md says `list` is
  applied pointwise like any scalar function.
- **Pointwise:** `list` of a list of types is pointwise: `list([int, text])`
  gives `[list(int), list(text)]`. Test it, nested too, plus
  `count(list([int, text]))`, `list(rows)`, `list({})`, `list([])`,
  `list((int?)?)`, `list([int, text?]?)`, `rows.(list(int))`,
  `rows[mark > 1000].(list(int))`.
- **Names, as tests:** bare `list`, `list?`, `list(list)`; `{list: 1}.list`;
  `{list: 1}.(list(int))`, `{list: int}.(list(list))`, `1 | list =>
  list(int)`; `{list(int)}`; `[list(int), int]`; `list(int) = list(int)`.
- **Left as is pending the owner:** `list(item: int)` gives `function 'list'
  has no parameter 'item'` (a positional parameter given by name); the
  owner is deciding whether it stays an error, and its text follows.
  Snapshot it as it is.
