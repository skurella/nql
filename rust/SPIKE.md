# Rust port spike

A spike of the whole Rust implementation, following
`docs/directions/2026-12-09-rust-port.md`. Its code is not merged; it
answers whether the plan works, and measures how far Rust matches Python.

- **It works on #208's types and values.** Parser, builder, executor,
  tooling and playground run in Rust; #208's `types/` is used unedited.
- **Two corpus queries differ from Python**, both on an int literal of 401
  digits; every other difference in generated queries is a departure listed
  below.
- **One thing in #208 should change before it merges:** cloning a type is
  deep, which makes some short queries take exponential time (finding 1).

Base: `origin/types-and-values` at fef06615 ("Types and values in Rust",
#208), on `rust-port` 886627a3, with Python as that base has it. The first
spike, on `main` at 5f4a2bf2, is commit c1af2d37 (in the history of the
branches `packages-spike` and `streaming-spike`); its `rust/SPIKE.md` holds
its chunk plans and results.

## Findings on "Types and values in Rust" (#208)

What the types mean matched Python everywhere it was compared. These are
about cost and convenience, most important first.

1. **Cloning a type is deep.** `Kind::Struct` owns its fields and their
   names, `Kind::List` its element, so a type that holds another twice
   doubles at each step. `{a: 1} | {a: it, b: it} | … | 1`, whole query:

   | Query | As #208 has it | Shared (`Arc`) | Python |
   | --- | --- | --- | --- |
   | 16 steps, 2 fields | 189 ms | 6–7 ms | about 1 ms |
   | 20 steps, 2 fields | 3,256 ms | 6–7 ms | about 1 ms |
   | 12 steps, 3 fields | 841 ms | 6–7 ms | about 1 ms |

   Shared means `fields: Arc<[FieldDef]>` and `item: Arc<NqlType>`, about 29
   changed lines: `spike-review-tools/rebase/shared-types.patch`. It was
   timed on these queries; the tests were not run on it. Comparing two such
   types still walks both, unless `==` checks for the same `Arc` first.
2. **A list type value is cloned deeply per row**: `TypeValueKind::List` is a
   `Box`. An `Arc` would do.
3. **`Value` is 32 bytes** because `TypeValue` is inline in `Scalar`; behind an
   `Arc` or `Box` it is 24, for every int in every list.
4. **`TypeValue` and `TypeValueKind` do not derive `Hash`**, and types are
   group keys (`group(.., by: {t})` with `t` a type).
5. **`conforms` checks a struct's field count**, where Python also checks the
   names in order. A reader that builds positional structs must check names.
6. **`cardinality()` allocates a `Vec` and clones each alignment**; node checks
   and the builder call it often. An iterator or a prefix comparison would
   do.
7. **`error_among(&[Value])` fits a list's elements, not a row's operands**,
   which live in different lists: a kernel gets `&[&Value]`.
8. **`types::test_support` is private to `types`**, so every other module's
   tests need a copy; `pub(crate)` would share it.
9. **Missing helpers**, written again in several modules: reading a scalar out of
   a `Value` (`as_int` and the like); making a primitive or struct `NqlType`,
   a fresh `Alignment` or `Axis`, an error `Value`.
10. **`Debug` of a type prints addresses and nesting**, so a failed node check
    is hard to read; the type's text would be better.
11. **`==` on `ElementKind` includes the alignments of list fields**, which
    deserves a line in its docs.
12. **A struct value has no names**, so writing one walks value and type
    together. Two modules do (`exec/json.rs`, the wasm bridge); a shared
    visitor could serve both.

A question about the language, not about #208: `s_null ?? {g: mark, marks: xs}`
is rejected when the two sides' list fields have different alignments, where
a list literal accepts both shapes. Rust does as Python does.

## Departures from Python

Only the first two rows are rules applied to Python's text before
comparing; the corpus queries of the third stay listed in
`unmatched.json`. `rust_diff.py` and `parse_diff.py` classify the rest,
checking both sides' outcomes. Each is in the decisions log.

| Rule | Python | Rust |
| --- | --- | --- |
| Literals in AST and plan | `literal True`, `literal 'a'` | `literal true`, `literal "a"` |
| Scan key | `scan 'students'` | `scan "students"` |
| Int literal beyond 64 bits (2 corpus queries) | AST, plan, `execution error: operand or result too large for a float` | `parse error: integer literal out of range` |
| Int arithmetic beyond 64 bits | a big int | `integer overflow` error value |
| AST deeper than 256 (`1+1+…` of 257 terms) | a result up to ~1000 terms, then a crash | `parse error: expression nested too deeply` |

The literal rule reads Python's `repr` (quote choice, `\x..` escapes) and
writes `format_literal`; it applies only to `literal …` lines of the
`ast:` and `plan:` sections, never the query, snippet or result.

## Decisions log

1. **Harness: the merged one.** The first spike read the `.ambr` files with
   its own tool; now `nql-conformance` (#200, #206) does, extended with the
   plan and result stages and the subcommands `parse-probe` and `outcomes`.
2. **Literal text.** Options: copy Python's `repr` (`True`, `'a'`) or write
   NQL literal syntax. Chosen: NQL syntax, as `plan_graph.py`'s
   `_nql_literal` already does, rewritten by rule; the plan doc asks Rust
   not to copy `repr`. The owner's question of how the plan writes a
   literal stays open; this is the spike's answer.
3. **Keywords.** (Also counted: a keyword where only a name fits, e.g.
   `f(a: 0, true)`: Python fails at `)`, Rust at `true`; a digit before a
   keyword, `20and24`.) Options: a basic lexer (keywords never name a field; breaks
   the corpus query `{x: 1}.not`), emulate Lark's contextual lexer
   (depends on parser state), or keywords become `IDENT` after `.` or
   before `:`. Chosen: the last, a rule stated on the text alone, which
   keeps every corpus query, with `and`/`or` names in operand position as
   Python has them, and accepts `{not: 1}`, `{true: 1}`, `f(not: 1)` too.
   Differences counted on generated queries: Python lexes `1 andy` as
   `1 and y` (its lexer has no `IDENT` there), Rust as `1` `andy`; messages
   on invalid queries (`a => b`: Python `'>'` at column 4, Rust `'=>'` at
   column 3; `x.1`: `'1'` at 3 against `'.1'` at 2). The owner's rule is
   open.
4. **Text escapes**: Python's string-literal escapes; a malformed one, a
   surrogate and `\N{...}` are parse errors instead of a crash or a lone
   surrogate.
5. **AST depth limit 256**, a parse error past it. Python crashes with
   `RecursionError` near 165 nested structs and near 1000 terms of
   `1+1+…`; Rust must not overflow its stack, natively or in wasm.
6. **64-bit ints**, as the plan doc decides; arithmetic that leaves the
   range is an error value `integer overflow`. Python's message
   `operand or result too large for a float` for an int too large to
   convert cannot occur.
7. **Int literals beyond 64 bits** are a parse error. So
   `-9223372036854775808` cannot be written (it is `-` applied to an
   out-of-range literal). Departure on 2 corpus queries.
8. **Corpus alignments** are an index into the catalog's list, as the merged
   corpus export writes them. The first spike's names (`path#2`) are gone.
9. **Coding started before the last plan review round** in the first spike;
   the rebase's plan was reviewed first. No longer matters.
10. **NaN group keys.** Python groups NaN keys by object identity (one
    NaN broadcast to every row is one group; NaNs computed per row are
    separate groups), which Rust cannot reproduce. Options: NaN never
    equal, or all NaN keys one group. Chosen: all NaN keys are one group,
    as SQL's `GROUP BY` does; a language question for the owner. No corpus
    catalog holds NaN and querydiff makes none, so it shows only on
    hand-written probes.
11. **Outcome values**: querydiff records Python's `repr` of a result
    (dict keys in type order, `True`, `None`, `nan`); `nql-conformance
    outcomes` writes that form too.
12. **Snapshot test, both bridges.** As the design doc asks; the wasm
    run compares by rule against the committed snapshot rather than its
    own snapshot file, so one committed snapshot stays Python's.
13. **The wasm is served as a static asset** under a content-hashed name,
    not through a route as the design doc says: a route would put the
    binary in the worker bundle and lose streaming compilation.
14. **`exec` needs `stdlib`: no longer applies.** #208 has `conforms` in the
    core, given how a type catalog holds each primitive.
15. **The builder's scope is a value**, a persistent `Rc` list whose
    output frame is shared and grows in place as Python's does, not the
    one stack the design doc decides: `apply_argument` enters a scope
    inside a call, which a stack makes awkward.
16. **`sum` of ints checks only the result** (an `i128` accumulator), so
    `[MAX, 1, -1]` is `MAX` as in Python; the comparison's 64-bit oracle
    checks the same.
17. **Unicode version.** `py_isprintable` uses the `unicode-general-category`
    crate (Unicode 16); Python 3.13 uses 15.1, so ~1000 newly assigned code
    points are written raw in Rust's `unexpected character` message and
    escaped in Python's.
18. **Line breaks inside a text literal** other than `\n`: only U+0085,
    U+2028 and U+2029 are written raw by `format_literal` (JSON style);
    Python's `repr` escapes them, so an AST line with one reads differently.
    None in the corpus, 1–2 in 50,000 generated queries.
19. **A panic inside a stage traps the call it is in.** `panic = "abort"` has
    no `catch_unwind` in wasm. So the optional facts are computed in calls of
    their own (`run_facts`, `check_spans`, `schema`), which the wrapper lets
    fail: the fact is left out (or `schema` and `spans` are `null`) where
    Python's bridge returned `None`, the result or error of the query is
    kept, and the wrapper rebuilds the instance. The facts' calls parse and
    build the query again (cheap next to running it). A panic in the run
    itself still throws, as an execution error. Such a failure is a bug the
    corpus did not find.
20. **`corpus.json` is the merged export's format** (`{catalogs, corpus}`, each
    entry with its name and catalog, in order). The first spike's own
    additions are gone.
21. **Catalog text is sliced from `corpus.json`, not re-serialized**
    (`web/scripts/corpusCatalogs.mjs`): a JS number loses the `casts`
    catalog's 2^53 + 1.
22. **The literal rewrite lives in the library** (`nql::syntax::pyrepr`) so
    the harness and the wasm export share it.
23. **wasm-bindgen `=0.2.130`**, profile `wasm` (opt-level `s`, LTO, no
    wasm-opt, which is not installed). The struct nesting limit is 127
    levels in queries (a struct adds two AST levels); a chain of ` ?` on a
    cast target reaches 254.
24. **The grammar is split by whether an expression ends in a cast target**
    (new; see "Shared design changes"): `lalrpop` rejects the conflict Lark
    resolves as a shift. The trees are Lark's.
25. **`::`, `::?` and `??` are lexed longest first** (new), and a keyword
    before `::` or `::?` stays a keyword, after them `not` is a name.
26. **One rewriting rule in the harness** (new): only the spelling of
    literals and scan keys is rewritten; every other departure stays in
    `unmatched.json`, where a review sees it.

## Results (measured)

### Corpus

`nql-conformance`, 1,622 queries against Python's committed snapshots, no
panic:

| Stage | Matched | Differing |
| --- | --- | --- |
| ast (incl. parse errors) | 1620 | 2 |
| type | 1253 | 2 |
| plan (incl. annotation errors) | 1614 | 2 |
| result (incl. execution errors) | 1253 | 2 |

The two are the same at every stage: `10…0 + 0.5` and `10…0 < 0.5` with an
int literal of 401 digits, a parse error in Rust (decision 7).

### Generated queries

`python/tools/rust_diff.py`: `querydiff.py`'s corpus and generators; error,
type, plan text, plan graph, hovers and result compared. Python runs with
an oracle that computes ints in 64 bits, so an overflow is compared like
any other value. "i64-max" replaces the generators' `10^400` by
`9223372036854775807`, so that those queries run in both.

| | 5000 + 2000, seed 1 | i64-max | 20000 + 5000, seed 3 | i64-max |
| --- | --- | --- | --- | --- |
| Queries | 13,121 | 13,121 | 38,604 | 38,604 |
| Identical | 12,924 | 13,079 | 38,109 | 38,562 |
| Int literal beyond 64 bits (decision 7) | 160 | 5 | 458 | 5 |
| Other parse differences (below) | 37 | 37 | 37 | 37 |
| Unexplained, crash or timeout | 0 | 0 | 0 | 0 |
| (Queries that overflow, counted above) | 76 | 45 | 210 | 128 |

The 37 come from string literals in the Python tests, so they are the same
in each run: 9 `=>`, 9 keyword before `:`, 8 text escapes, 2 `1 andy`, 2
`x.1`, 7 single ones.

`python/tools/parse_diff.py`: random tokens, grammar-built queries and
mutations; the whole error text and AST are compared, and a query with a
keyword before `:` is compared again with the keyword renamed.

| Category | 35,000, seed 1 | 35,000, seed 2 |
| --- | --- | --- |
| Identical | 33,504 | 33,525 |
| `=>` one token (decision 3) | 593 | 540 |
| Keyword before `:` (decision 3) | 382 | 450 |
| Keyword prefix of a name, `1 andy` (decision 3) | 312 | 287 |
| `x.1` split (decision 3) | 102 | 89 |
| Text escapes (decision 4) | 36 | 44 |
| Int literal beyond 64 bits (decision 7) | 28 | 22 |
| Depth limit (decision 5) | 15 | 15 |
| Keyword where only a name fits, or that does not fit before `:` (decision 3) | 9 | 10 |
| `f(a: 1, b::c)` (decision 25) | 6 | 0 |
| Keyword before `:` and one more of the above | 13 | 18 |
| Unclassified | 0 | 0 |

### Playground

`npm test`: 367 pass. Rust wasm against Python's committed snapshot: 1,746
matched, 2 listed as divergent (the two above), 0 failing; raw values
compared strictly with Pyodide on 1,756 queries and 4 schemas. Typecheck,
build and the smoke test (3 of 3, Chromium) pass; queries at the depth
limits do not trap in Node or Chromium.

| | Pyodide (this base) | Rust wasm |
| --- | --- | --- |
| Cold load to the first result (median of 3) | 3,792 ms | 999 ms |
| Transferred | 6.98 MB | 0.60 MB |

The wasm is 865,749 bytes raw, 218,337 gzip; its glue 15,033 and 4,089.

### Reviews by area

| Chunk | Substantive findings of the Fable review | Evidence |
| --- | --- | --- |
| Plan | grammar conflict, keyword rule at `::`, kernels borrowing, one rewrite rule (all changed before coding) | |
| R1 syntax | none in the parser; holes in `parse_diff.py`'s classifier (fixed); a NUL after a backslash was accepted (fixed) | seeds 1–4, 35,000–50,000 queries each |
| R2 nodes | none | line by line |
| R3 stdlib | the corpus reader accepted malformed data silently (fixed) | 680,000 kernel cases, 0 differences |
| R4 builder | exponential time from deep type clones (finding 1 above); debug builds near the stack limit at the depth limit (fixed) | about 412,000 queries with spans and per-node types, 18,000 deep nestings, 0 differences |
| R5 executor | none | Python's own plans of 1,253 corpus queries, 60,000 JSON values, 100,000 helper cases, 0 differences |
| R6 tooling, comparison | none in Rust; the 64-bit oracle flagged queries instead of computing their result (fixed) | raw tooling JSON byte-equal on 1,738 queries and 4 schemas |
| R7 web | none in Rust; snapshot update failed on the run that changed it, schema comparison covered 2 of 4 catalogs (fixed) | strict raw comparison of both bridges |
| Fixes, two rounds | none in Rust; `parse_diff.py` filed some planted parser bugs as departures (fixed: 5,056 planted differences on 40,000 queries, all reported) | 160 hand-written 64-bit boundary queries; three runs with new seeds, 79,015 queries, 0 unexplained |

## Python bugs found

1. A malformed text escape (`"\x4"`, `"\u12"`, `"\N"`, `"\N{}"`), a bare
   CR or a NUL inside a text literal crash the parser with `VisitError`
   instead of a `ParseError`.
2. `"\ud800"` is accepted and holds a lone surrogate (Pyodide crashes on it).
3. Deep nesting crashes with `RecursionError`: about 165 nested structs,
   248 nested lists, 331 unary `-`, 332 terms of `1+1+…`.
4. Lark's contextual lexer: `{and: 1}` parses and `{not: 1}` does not;
   `1 andy` lexes as `1 and y`; `x.true` is a field access.
5. NaN group keys group by object identity (decision 10).
6. `parser.py` `_end_of_tokens`' docstring says "past trailing whitespace
   and comments"; the code returns the end of the last token.

## Found and not done

- Planted bugs the comparison scripts still accept: a depth error with the
  wrong snippet, or below the limit where Python itself crashes; which of two
  bad literals is reported; an int beyond 64 bits accepted under a field
  named by a keyword. Rust has none of them; its unit tests cover the depth limit.

- **CI.** The `rust` job exists and covers the crates. Still needed for the
  playground: the `changes` job must stop skipping the web jobs when only
  `rust/` changes; `web` and `deploy-web` need the Rust toolchain, the wasm
  target, `wasm-bindgen-cli 0.2.130` and a cargo cache, and
  `node scripts/stage-test-assets.mjs` beside `stage-assets`; the preview
  workflow no longer needs its `uv` steps. `npm test` needs cargo, and
  `uv sync` for the Pyodide side.
- `web/scripts/preview-prs.sh` without `uv sync` may not preview a pull
  request from before the switch.
- `web/components/LandingPage.tsx` still says that the Python reference
  implementation interprets the language end-to-end; the wording is the owner's.
- Before and after screenshots of the loading text are owed at the real pull
  request (`web/AGENTS.md`).
- The production wasm carries a few exports that only tests use.
- `wasm-opt` is not installed: size and speed with it, and with opt-level
  3, not compared.
- Depth-limit queries ran on V8 only (Node, Chromium), not Firefox or
  Safari.
- The three "ambiguous signature" builder messages cannot be reached with
  the default type catalog; no test with a custom type catalog covers them.
- Dev only: after Fast Refresh the glue counter restarts and may reuse a
  trapped instance; a deterministic schema trap is retried on each rebuild.
- The design doc says the Python sources are served by an auth-gated
  route; no auth exists in `web/`.

## How it was built

### What replaces the spike's own

| Spike | Now |
| --- | --- |
| `types/{element,cardinality,ty,alignments,walk,value}.rs` | #208's `types/`, used as they are. A change there is a finding to report, not an edit, unless nothing works without it |
| `same_type`, `same_element`, `same_cardinality` | `==`; without alignments, `same_apart_from_alignments` |
| `NqlType { element, cardinality, optional }` | `NqlType { kind, optional }`, list types nest; `cardinality()`, `depth()`, `element()`, `element_kind()`, `strip`, `wrap` |
| `Value::Int(..)` and the other scalars | `Value::Scalar(Scalar::..)`; lists and structs are `Arc<[Value]>`; an error is `ErrorValue`; a type is a value (`Scalar::Type`) |
| `std::conforms` | `types::value::conforms`, given how a type catalog holds each primitive |
| `TypeFormatter` in `plan/format.rs` | `types::type_text::TypeFormatter` |
| `nql-cli`, its `conformance` and `.ambr` reader | `nql-conformance`: its reader, `describe`, `BUILT`, `unmatched.json`; the spike's `parse-probe` and `outcomes` become subcommands beside `update` |
| `python/tools/export_corpus.py`, `corpus.json` as the spike had them | those on the base (alignments by index, types as `{kind, optional}`, corpus entries with names in order) |
| feature and module `std` | `stdlib` |

### Shared design changes

- `error.rs`, `syntax/{span,pychar,error_format,literal_text}.rs` are in
  place before the chunks start. `literal_text::format_literal(&Scalar)`
  writes a type as a query does (`int?`).
- `exec` no longer enables `stdlib` (decision 14 falls away): `conforms`
  is core.
- **Type catalog** (core trait): `primitives() -> &[CatalogPrimitive]`,
  `conversions()`, `literal(form, &Scalar) -> (NqlType, Scalar)`,
  `representation(&CatalogPrimitive) -> Representation`,
  `conversion(&PrimitiveType, &PrimitiveType)`,
  `implicit_conversion(ElementKind, ElementKind)`.
  `Conversion.apply: fn(&Scalar) -> Result<Scalar, String>`.
- **Functions** (core). One `FunctionCatalog { functions: HashMap<String, Arc<dyn Function>> }`,
  operators included. As `signatures.py`:
  `PassedBy { Position, Name }`, `DefaultArgument { AllFields, ItAsValue }`,
  `Parameter<T> { name, param_type: T, passed_by, default, example }`,
  `Signature<K> { parameters: Vec<Parameter<PrimitiveType>>, result, kernel: K }`,
  `check_signatures(owner, signatures, minimum, maximum)`,
  `choose_signature` among those with as many parameters as arguments.
  - `ScalarOp { name, signatures: Vec<Signature<ScalarKernel>>, takes_null_and_error_elements }`,
    `ScalarKernel = fn(&[&Value]) -> Result<Value, String>`: one element per
    operand, never a list, borrowed so that no row is cloned. A node holds `ScalarSignature { op: Arc<ScalarOp>, index }`.
  - `trait Aggregate` and `AggregateSignature` as before.
  - `trait Function { name(); signatures_parameters() -> Vec<ParameterList>; build(&self, &mut dyn Call) -> Result<NodeId, NqlError>; as_scalar(&self) -> Option<&Arc<ScalarOp>> }`
    (`as_scalar` is Python's `case ScalarFunction()` in `Builder._operator`).
    `ScalarFunction` (wrapping an `Arc<ScalarOp>`) and `AggregateFunction`
    are core, with the bodies of Python's `build`.
  - `trait Call`: `span`, `context`, `type_catalog`, `parameter_names`,
    `uses_default_argument`, `argument`, `lift(producer, donor, span)`,
    `cast`, `apply_argument`, `set_span`, `function_span`, and the arena's
    `plan()` and `add(kind, output_type)`.
- **Nodes** as `planner/lqp/__init__.py` on the base: `Struct { fields }`,
  `Projection { input, value, depth }`, `Lift { producer, donor, zip_depth, depth }`,
  `Function { signature, arguments }` in place of the binary and unary
  nodes; the others keep their fields. Every `__post_init__` check.
- **Spans of nodes.** `_CallSpanVisitor` and `_argument_inputs` are gone:
  a function gives each node it builds its span (`set_span`), and its
  result gets the call's.
- **Comparing with Python.** The harness compares text exactly. One rule,
  in `nql-conformance/src/departures.rs`, rewrites Python's description
  before comparing: `repr` of a literal and of a scan's key (a type
  literal, `literal int?`, is written alike by both and passes
  unchanged). Departures on a few queries, such as an int literal beyond
  64 bits, stay listed in `unmatched.json`, which is reviewed.
  `describe` has one file per stage (`describe/{ast,plan,result}.rs`) and
  runs each query on a 64 MB thread, turning a panic into a section that
  differs. The coordinator sets `BUILT` and regenerates `unmatched.json`.
- Repo gates: edition 2024, `clippy -D warnings` with every feature, with
  none and with each alone, `cargo doc -D warnings`, `--locked`.

- **Grammar.** Lark resolves `cast_target "?"` as a shift; `lalrpop`
  rejects the conflict, so the rules are split by whether an expression
  ends in a cast target (same trees as Lark, checked on probes):

  ```text
  Postfix     = PostfixOpen | CastExpr
  PostfixOpen = Base Body | BaseOpen
  Base        = BaseOpen | CastExpr
  BaseOpen    = Postfix "!" | PostfixOpen "?" | Base "[" [Binder] Expr "]" | Atom
  CastExpr    = Postfix "::" CastTarget | Postfix "::?" CastTarget
  CastTarget  = Atom | CastTarget "?"
  ```
- **Keyword rule** (decision 3), with the new tokens: a keyword is a name
  before `:` but not before `::` or `::?`; `not` is a name also after `::`
  and `::?`; `?` can end an expression. `f(a: 1, b::c)` is an error on
  both sides with another token (Python `':'`, Rust `'::'`).
- **Homes.** `KEYWORD_OPERATORS` in `syntax/ast.rs`; `call_parameters`
  replaces `bind_arguments`; a cast gives `casts are not implemented yet`
  without visiting its children; a scalar function builds its untyped
  parameter lists once; `ElementKind` values are made owned before a
  `Call` method that needs `&mut`.
- **Tests outside `types/`** cannot use its private `test_support`; the
  plan's own is `plan/test_support.rs`, `pub(crate)`, which `exec` and the
  others use. A feature's tests that need `stdlib` are gated on it.

### Chunks

Sonnet coders, one worktree each, at most two at a time (4 cores, 15 GB,
`CARGO_BUILD_JOBS=2`); a Fable review per chunk and per round of fixes.
A coder takes the first spike's file with `git show spike-old:<path>` and
ports it, reading the Python on the base, not the first spike's Python.

| Chunk | Delivers | After | Checked by |
| --- | --- | --- | --- |
| R1 syntax | `syntax/` with the grammar's new forms (`x?`, `x::T`, `x::?T`), `??` and `::?` lexed longest first, `ValueProjection.suffix_span`, the changed messages; `describe`'s `ast` stage, `departures.rs`, `parse-probe`; `parse_diff.py` generating the new tokens | | `ast` on the corpus; `parse_diff.py` |
| R2 plan nodes, catalog interfaces | `plan/{catalog,functions,node,slots,format}.rs` as above, with tests | | unit tests; plans copied from snapshots |
| R3 stdlib | default type catalog, `stdlib/{scalar_functions,aggregates}.rs`, `list` and `?` on types, reading `corpus.json`'s catalogs | R2 | kernels against Python; catalogs' values conform |
| R4 builder | `plan/{scope,arguments,builder}.rs`, `group`, `flatten`, `has_value`; `describe`'s `type` and `plan` stages, plan checks | R1, R3 | the corpus |
| R5 executor | `exec/`, the result JSON writer (a type as its text), `describe`'s `result` stage | R3; R4 for the corpus | the corpus; fuzzed values |
| R6 tooling, generated queries | `tooling/`, `outcomes`, `rust_diff.py` with the optional catalog's generator | R4, R5 | `rust_diff.py` |
| R7 web | `nql-wasm`, the first spike's `web/` changes on the base's `web/`, both-bridge snapshot test | R6's tooling | `npm test`, build, smoke test |

R1 beside R2; R3; R4 beside R5; R6; R7.
