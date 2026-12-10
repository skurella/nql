# Rust port spike

A spike of the whole Rust implementation, following
`docs/directions/2026-12-09-rust-port.md`. Its code is not merged; it
answers whether the plan works, and measures how far Rust matches Python.
This file holds the plan of each chunk, the decisions log and the
measured results.

## Architecture

The layout is the plan doc's:

```text
rust/
  Cargo.toml            workspace
  corpus/corpus.json    catalogs and families, written by python/tools/export_corpus.py
  crates/nql/src/
    syntax/   span, lexer, grammar (lalrpop), AST, AST text, parse errors, error snippet
    types/    element, cardinality, alignment, NqlType, type text, values
    plan/     LQP nodes in a vector, node checks, plan text, scope, builder,
              catalog interfaces (schema, type, function)
    exec/     executor                                    feature "exec"
    std/      default type catalog, operators, aggregates,
              group/flatten/has_value, JSON catalogs       feature "std"
    tooling/  plan graph, type spans, schema display       feature "tooling"
  crates/nql-cli/       `nql` binary: run a query, describe it as the snapshots do,
                        conformance over the corpus, outcomes for generated queries
  crates/nql-wasm/      the playground bridge (wasm-bindgen)
```

### Shared design (every chunk follows it)

- **Spans** count Unicode code points, as Python's do. The lexer works on
  bytes and converts to code-point offsets when it builds a `Span { start, end }`.
- **Errors.** `NqlError { kind: ErrorKind, message: String, span: Span }`,
  `ErrorKind = Parse | Annotation | Unsupported`. A user's error is a
  `Result<_, NqlError>`; an internal bug panics (`assert!`). Execution
  errors are `ExecutionError(String)`.
- **AST.** An enum per Python class (`ast.py`), every node with a `span`
  and an `AstId(u32)` the parser assigns in creation order. Boxes for
  children.
- **Alignment** is an identity token: `Alignment { id: u64, origin: Origin }`,
  `Origin = Catalog(String) | Minted(Minted)`, equality and hashing by `id`
  only; ids from a process-wide `AtomicU64`. `Minted = Rows | Groups | Value | Literal | Picked`.
- **Types.** `Axis { alignment, optional }`, `Cardinality = Vec<Axis>`,
  `Element = Primitive(PrimitiveType(String)) | Struct(StructType { fields: Vec<FieldDef { name, ty: NqlType }> })`,
  `NqlType { element, cardinality, optional }`. Owned and cloned; no
  interning. The functions of `types/type.py`, `cardinality.py`,
  `alignments.py`, `walk.py` are ported one for one with the same names.
- **Values.** `enum Value { Null, Bool(bool), Int(i64), Float(f64), Text(Rc<str>), Struct(Vec<Value>), List(Vec<Value>), Error(Rc<str>) }`.
  A struct holds its fields' values in the order of its type's fields;
  field names come from the type. Ints are 64-bit; arithmetic out of range
  gives an error value.
- **Type catalog** (core trait, `plan/catalog.rs`): `primitives()`,
  `conversions()`, `literal(form, value) -> (NqlType, Value)`,
  `conversion(source, target)`, `implicit_conversion(source, target)`.
  `Conversion { source, target, implicit, apply: fn(&Value) -> Result<Value, String> }`.
- **Schema catalog** (core struct): ordered `(name, NqlType, Value)` entries.
- **Function catalog** (core, `plan/functions.rs`): plain data where it can be.
  - `Signature<K> { parameters: Vec<PrimitiveType>, result: PrimitiveType, kernel: K }`.
  - `BinaryOp { name, signatures: Vec<Signature<BinaryKernel>> }`,
    `UnaryOp { name, signatures: Vec<Signature<UnaryKernel>> }`, held as `Arc`.
    `BinaryKernel = fn(&Value, &Value) -> Result<Value, String>` taking
    present, non-error scalars; `takes_nulls: bool` on the op for `and`/`or`
    (which see null and error operands themselves).
  - A node holds `OpSignature { op: Arc<BinaryOp>, index: usize }`: the
    operator and which of its signatures, so "the signature is one of the
    operator's" holds by construction.
  - `trait Aggregate { name(); takes_error_elements(); signature_for(&NqlType, &dyn TypeCatalog) -> Result<AggregateSignature, String> }`;
    `AggregateSignature { declared_by: Arc<dyn Aggregate>, element: NqlType, result: NqlType, kernel: fn(&[Value]) -> Result<Value, String> }`.
  - `trait ListFunction { parameters(); build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError> }`,
    with `Call` as `declarations.py` has it. Defined by the builder chunk.
  - `FunctionCatalog { functions: HashMap<String, Arc<dyn ListFunction>>, binary: HashMap<String, Arc<BinaryOp>>, unary: ... }`.
  - `choose_signature` as `signatures.py`.
- **Plan.** `Plan { nodes: Vec<Node> }`, `NodeId(u32)`, `Node { kind: NodeKind, output_type: NqlType }`.
  `NodeKind` has one variant per Python node class, edges as `NodeId`.
  `plan.add(kind, output_type) -> NodeId` runs the checks of that class's
  `__post_init__` (panics on violation). Children are always added before
  parents, so id order is a topological order.
- **Text forms.** `TypeFormatter` (alignment names A, B, … in first-seen
  order), `format_lqp(plan, root, &mut TypeFormatter)` (post-order from the
  root, `%N` is the position in that walk), `format_ast`, `format_error`
  (message + snippet): all as Python writes them, except the rules of
  "Departures" below.
- **Executor.** Evaluates the nodes reachable from the root in id order
  into a `Vec<Option<Value>>`; each node's value is computed from its
  children's. The per-node functions are `executor.py`'s.

## Chunks

Each chunk is one Sonnet coder in its own worktree, reviewed by a Fable
reviewer when it lands. "After" names the chunks it needs.

| Chunk | Delivers | After | Checked by |
| --- | --- | --- | --- |
| C0 workspace | Crates and features (done by the planner); `python/tools/export_corpus.py` writing `rust/corpus/corpus.json` | | `cargo build`, with and without features |
| C1 syntax + harness | `syntax/`; `nql describe` printing the `query:`, `ast:` / `parse error:` sections; `nql conformance` comparing them with the `.ambr` snapshots | C0 | AST and parse-error sections of every corpus snapshot |
| C2 types + plan nodes | `types/`, values, catalog interfaces (type, schema, function: operators and aggregates), `plan/` nodes with their checks, `TypeFormatter`, `format_lqp` | C0 | Unit tests on hand-built types and plans |
| C3 std types, operators, aggregates | `std/`: default type catalog, every operator and aggregate of `builtins.py`/`declarations.py` with typed kernels; reading `corpus.json` catalogs into a `SchemaCatalog` | C2 | Unit tests; each corpus catalog's values conform to their types |
| C4 builder | Scope, builder for every construct, `ListFunction`/`Call`, aggregates as calls, `group`/`flatten`/`has_value`, spans per node; `describe` gains `type:`, `plan:`, `annotation error:`, `unsupported:` | C1, C2, C3 | Type and plan of every snapshot |
| C5 executor | `exec/`; `describe` gains `result:` / `execution error:` with Python's JSON text | C2, C3 (plans by hand), C4 for the corpus | Results of every snapshot |
| C6 tooling + generated queries | `tooling/` (plan graph, type spans, schema display); `nql outcomes` reading generated queries; `python/tools/rust_diff.py` generating queries with `querydiff.py`'s generator and comparing Python's outcomes with Rust's | C4, C5 | Generated-query diff counts |
| C7 nql-wasm + playground | `nql-wasm` exporting `runQuery`, `checkQuery`, `schema` as the Python bridge returns them; `web/` loading it in place of Pyodide; playground snapshot test and smoke test | C5, C6 | `npm test`, the playground snapshot, the smoke test |

Waves: C1 ∥ C2; then C3 (∥ C1 if still running); then C4 ∥ C5; then C6; then C7.

## Chunk plans

### C0: corpus export

`python/tools/export_corpus.py` (run with `uv run python tools/export_corpus.py`)
writes `rust/corpus/corpus.json`:

```json
{
  "catalogs": {"<name>": [{"name": "...", "type": T, "value": V}, ...]},
  "families": [{"test": "test_aggregates", "catalog": "<name>", "queries": ["..."]}]
}
```

- Catalog names: the `build_*_catalog` function name without `build_` and
  `_catalog` (`university`, `optional`, …), plus `sample` for
  `web/python/sample_catalog.py`'s `make_catalog()`.
- A type `T` is `{"element": E, "cardinality": [{"alignment": "<path>", "optional": b}], "optional": b}`;
  `E` is `{"primitive": "int"}` or `{"struct": [{"name": ..., "type": T}]}`.
  An alignment is written as its `CatalogEntry.path`; two axes with the
  same path are the same alignment (asserted by the tool: one Alignment
  object per path within a catalog).
- A value `V` is JSON, with floats marked so that `1.0` stays a float:
  `{"float": 1.0}`; ints, text, bools, null, lists and objects as JSON.
- `families` lists each snapshot test module of
  `tests/planner/snapshot/` with the family it tests (found by importing
  the module and reading the `Queries` it passes to `query_test`), its
  catalog's name, and its queries in order.
- A test (`tests/tools/test_export_corpus.py`) checks the committed file is current.

### C1: syntax and the harness

Ports `parser.py`, `grammar.lark`, `ast.py`, `ast_format.py`,
`error_format.py`, `span.py`, `errors.py`.

- **Lexer**: hand-written, feeding lalrpop an external token stream.
  Tokens as `grammar.lark`'s terminals. It is a *basic* lexer: `true`,
  `false`, `and`, `or`, `not` are always keywords (so `{and: 1}` is a
  parse error in Rust; a departure). Longest match: `!=` over `!`, `//` over
  `/`, `=>` over `=`, `--` comment to end of line, `??`. Numbers as Lark's
  `common.INT` / `common.FLOAT` (`1e3`, `.5`, `1.`). Text literals: Lark's
  `ESCAPED_STRING` (`"` … `"`, backslash escapes anything), then decoded:
  `\\`, `\"`, `\n`, `\t`, `\r`, `\0`, `\xHH`, `\uHHHH`, `\UHHHHHHHH`, `\'`, `\a`, `\b`, `\f`, `\v`,
  as Python's string literal syntax; an invalid escape (`"\x4"`) is a parse
  error `invalid escape ...` spanning the literal (Python crashes; departure).
- **Grammar**: `grammar.lalrpop` with the same rules and precedence as
  `grammar.lark`; built by `lalrpop` in `build.rs`; must have no conflicts.
  The transformer's actions (keyless field naming via `implied_name`,
  rejecting `it` as a field/binder name, the span rules of `_meta_span`,
  `_span_from`, `suffix_span`) are ported exactly.
- **Nesting limit**: a parse error `nesting too deep` once brackets nest
  deeper than 256 (Python hits its recursion limit near 165; departure).
  Checked in the lexer by counting open `(`, `[`, `{`, so the recursive
  passes after it never overflow the stack.
- **Parse errors**: the messages and spans of `parser.py`
  (`unexpected token 'x' at line L, column C`, `unexpected character 'x' ...`,
  `unexpected end of input ...`, `empty input`), with the token's text
  written as Python's `repr` of a str writes it.
- **`format_ast`**: as `ast_format.py`. A literal is written in NQL
  syntax: `literal 3`, `literal 2.5`, `literal "a\"b"`, `literal true`
  (a departure by rule: Python's `repr`). Floats are written as Python's
  `repr(float)` writes them (shortest round-trip digits, exponent form
  below 1e-4 and from 1e16, `inf`): one shared function `format_float`
  in `types/value.rs`.
- **`nql describe [--catalog NAME] QUERY`** prints Python's `describe`
  sections it can (`query:`, then `ast:` or `parse error:`).
- **`nql conformance [--stages ast,...]`** reads `corpus.json` and every
  `python/tests/planner/snapshot/__snapshots__/*.ambr` (syrupy format: a
  `# name: test_x[...]` line, a `'''` block, `# ---`), finds each query's
  snapshot by its family and query text, computes Rust's description, and
  compares each section present in both, after applying the departure
  rules (`rust/crates/nql-cli/src/rules.rs`) to Python's text. It prints,
  per stage, matched / differing / not yet produced, and writes each
  difference to `rust/target/conformance/<stage>.txt`. The query text in a
  `# name:` line is escaped by pytest; the harness matches by the
  `query:` section of the body instead.

### C2: types and plan nodes

Ports `types/*.py`, `values.py`, `catalog.py`, `types/catalog.py`,
`functions/signatures.py`, `functions/kernels.py` (the declarations only,
no kernels), `functions/catalog.py`, `planner/lqp/__init__.py`,
`planner/lqp/visitor.py` (as a slot walk used by the plan text),
`planner/lqp/format.py`.

- As "Shared design". Every check of every `__post_init__` is ported,
  with the same message, as an `assert!`.
- `format_lqp` writes `literal` values in NQL syntax as `format_ast` does,
  and `scan "name"` with double quotes (Python: `scan 'name'`, by rule).
- Unit tests build types and plans by hand: each node's check fires on
  a broken node (`#[should_panic]`), and `format_lqp` output on a plan
  equal to a corpus snapshot's (copied from `test_aggregates.ambr`).
- Builds without features: nothing here uses `std`.

## Departures from Python

Rules applied by the harness to Python's text before comparing. Each is
recorded in the decisions log.

| Rule | Python | Rust |
| --- | --- | --- |
| Literals in AST and plan | `literal True`, `literal 'a'` | `literal true`, `literal "a"` |
| Scan key | `scan 'students'` | `scan "students"` |

## Decisions log

Numbered; each names what was undecided, the options, the choice and why,
and what depends on it.

1. **Harness reads the `.ambr` snapshots directly.** Options: a JSON
   export of each query's description (the plan's "corpus as JSON"), or
   the syrupy files. Chosen: the `.ambr` files, which already hold the full
   description; the JSON export carries only catalogs and families. Depends:
   C1's harness.
2. **Literal text.** Options: copy Python's `repr` (`True`, `'a'`) or write
   NQL literal syntax. Chosen: NQL syntax, as the plan doc asks ("Rust does
   not copy these"), rewritten by rule. The owner's question of how the plan
   writes a literal stays open; this is the spike's answer.
3. **Basic lexer.** `true`, `false`, `and`, `or`, `not` are keywords
   everywhere, so none can name a field. Python's contextual lexer accepts
   some (`{and: 1}`) and not others (`{not: 1}`). Chosen: the consistent rule,
   the plan doc's groundwork ("the lexer tries every token") not being on
   `main`. Queries that differ are counted, not ruled.
4. **Text escapes.** Python's string-literal escapes, with an invalid one a
   parse error instead of a crash.
5. **Nesting limit 256** for brackets, a parse error past it.
6. **64-bit ints**, as the plan doc decides; an overflow is an error value
   `integer overflow`.
