# Rust port spike

A spike of the whole Rust implementation, following
`docs/directions/2026-12-09-rust-port.md`. Its code is not merged; it
answers whether the plan works, and measures how far Rust matches Python.

## Rebase onto "Types and values in Rust" (#208)

Base: `origin/types-and-values` at fef06615, on `rust-port` 886627a3. The
first spike (head c1af2d37) forked at 5f4a2bf2; its commits are collapsed
and its code is brought over chunk by chunk, each ported to #208's types
and to Python as this base has it. Until a chunk below has landed, the
sections after this one describe the first spike.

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

### What #208 made harder, or should change

1. `types::test_support` is private to `types`, so every other module's
   tests need their own copy; `pub(crate)` would share it.
2. `TypeValue` and `TypeValueKind` do not derive `Hash`, and types are
   group keys (`group(.., by: {t})` with `t` a type).
3. `Value` is 32 bytes because `TypeValue` is inline in `Scalar`; behind an
   `Arc` or `Box` it is 24, for every int in every list.
4. `conforms` checks a struct's field count, where Python also checks the
   names in order; a reader that builds positional structs must check names.
5. `error_among(&[Value])` fits a list's elements, not a row's operands,
   which live in different lists.
6. `Kind::Struct` owns its fields and their `String` names, so cloning a
   type is deep; it happens per node, not per row.
7. No accessor reads a scalar out of a `Value` (`as_int` and the like), so
   `stdlib` has private readers.
8. No short constructor for a primitive `NqlType`: every site writes the
   struct literal.
9. `cardinality()` allocates a `Vec` and clones each alignment; node checks
   and the builder call it often. An iterator or a prefix comparison would
   do.
10. `Debug` of a type prints addresses and nesting, so a failed node check
    is hard to read.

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
  bytes and converts to code-point offsets when it builds a
  `Span { start: usize, end: usize }` (`syntax/span.rs`).
- **Errors** (`error.rs`, core). `NqlError { kind: ErrorKind, message: String, span: Span }`,
  `ErrorKind = Parse | Annotation | Unsupported`. A user's error is a
  `Result<_, NqlError>`; an internal bug panics (`assert!`). Execution
  errors are `ExecutionError(String)`.
- **AST.** An enum per Python class (`ast.py`), every node with a `span`
  and an `AstId(u32)` the parser assigns. A node the builder synthesizes
  (a default argument, `arguments.py`) gets `AstId::SYNTHETIC`; it is never
  recorded. Boxes for children.
- **Literal values** (`types/value.rs`, core): `LiteralForm = Int | Float | Text | Bool`;
  the parser stores the parsed value as a `Value` (`Int`, `Float`, `Text`, `Bool`).
  `format_literal(&Value) -> String` is the one writer of a literal in
  NQL syntax, as `tooling/plan_graph.py`'s `_nql_literal` does:
  `true`/`false`, text as `json.dumps(value, ensure_ascii=False)` writes it,
  numbers as Python's `repr`. `format_float(f64)` is Python's
  `repr(float)`: shortest round-trip digits; positional when
  `1e-4 <= |x| < 1e16`, with `.0` when integral (`1.0`, `-0.0`); otherwise
  exponent form with a sign and at least two exponent digits (`1e+16`,
  `1.5e-07`); `inf`, `-inf`, `nan`.
- **Alignment** is an identity token: `Alignment { id: u64, origin: Origin }`,
  `Origin = Catalog(String) | Minted(Minted)`, equality and hashing by `id`
  only; ids from a process-wide `AtomicU64`. `Minted = Rows | Groups | Value | Literal | Picked`.
- **Types.** `Axis { alignment, optional }`, `Cardinality = Vec<Axis>`,
  `Element = Primitive(PrimitiveType(Arc<str>)) | Struct(StructType { fields: Vec<FieldDef { name, ty: NqlType }> })`,
  `NqlType { element, cardinality, optional }`. Owned and cloned; no
  interning. The functions of `types/type.py`, `cardinality.py`,
  `alignments.py`, `walk.py` are ported one for one with the same names.
- **Values.** `enum Value { Null, Bool(bool), Int(i64), Float(f64), Text(Arc<str>), Struct(Vec<Value>), List(Vec<Value>), Error(Arc<str>) }`.
  A struct holds its fields' values in the order of its type's fields;
  field names come from the type. Ints are 64-bit; arithmetic out of range
  gives an error value. Everything shared is `Arc`, so catalogs and plans
  are `Send + Sync`.
- **Type catalog** (core trait, `plan/catalog.rs`): `primitives()`,
  `conversions()`, `literal(form, &Value) -> (NqlType, Value)`,
  `conversion(source, target)`, `implicit_conversion(source, target)`.
  `Conversion { source, target, implicit, apply: fn(&Value) -> Result<Value, String> }`, `Clone`.
- **Schema catalog** (core struct): ordered `(name, NqlType, Value)` entries.
- **Function catalog** (core, `plan/functions.rs`), plain data where it can be:
  - `Signature<K> { parameters: Vec<PrimitiveType>, result: PrimitiveType, kernel: K }`.
  - `BinaryOp { name, takes_nulls: bool, signatures: Vec<Signature<BinaryKernel>> }`,
    `UnaryOp { name, signatures: Vec<Signature<UnaryKernel>> }`, held as `Arc`.
    `BinaryKernel = fn(&Value, &Value) -> Result<Value, String>`: it gets
    present, non-error scalars, except for an op with `takes_nulls`
    (`and`, `or`), whose kernel sees null and error operands and decides
    (`builtins.py` `_logical`). An `Err` becomes an error value.
  - A node holds `OpSignature<Op> { op: Arc<Op>, index: usize }`: the
    operator and which of its signatures.
  - ```rust
    pub trait Aggregate: Send + Sync {
        fn name(&self) -> &str;
        fn takes_error_elements(&self) -> bool;
        fn signature_for(self: Arc<Self>, element: &NqlType, types: &dyn TypeCatalog)
            -> Result<AggregateSignature, String>;
    }
    pub struct AggregateSignature { pub declared_by: Arc<dyn Aggregate>, pub element: NqlType,
        pub result: NqlType, pub kernel: fn(&[Value]) -> Result<Value, String> }
    ```
  - List functions, as `declarations.py`, with plan access on `Call`:
    ```rust
    pub enum Scoping { Value, Function }
    pub enum Default { AllFields, ItAsValue }
    pub struct Parameter { pub name: &'static str, pub scoping: Scoping, pub example: &'static str }
    pub struct NamedParameter { pub parameter: Parameter, pub default: Default }
    pub struct Argument { pub node: NodeId, pub span: Span }
    pub trait ListFunction: Send + Sync {
        fn name(&self) -> &str;
        fn positional_parameters(&self) -> &[Parameter];
        fn named_parameters(&self) -> &[NamedParameter] { &[] }
        fn build(&self, call: &mut dyn Call) -> Result<NodeId, NqlError>;
    }
    pub trait Call {
        fn span(&self) -> Span;
        fn context(&self) -> Cardinality;
        fn type_catalog(&self) -> &dyn TypeCatalog;
        fn uses_default_argument(&self, name: &str) -> bool;
        fn argument(&mut self, name: &str) -> Result<Argument, NqlError>;
        fn cast(&mut self, operand: NodeId, conversion: &Conversion, span: Span) -> NodeId;
        fn apply_argument(&mut self, name: &str, to: NodeId, it: Option<NodeId>) -> Result<NodeId, NqlError>;
        fn set_span(&mut self, node: NodeId, span: Span);
        fn function_span(&self, name: &str, field: &str) -> Span;
        fn plan(&self) -> &Plan;
        fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId;
    }
    ```
  - `AggregateFunction(Arc<dyn Aggregate>)` in core implements
    `ListFunction` with the body of Python's `AggregateFunction.build`;
    `std` declares the aggregates (`ScalarAggregate`, `Count`, `Single`)
    and registers each wrapped in it.
  - `FunctionCatalog { functions: HashMap<String, Arc<dyn ListFunction>>, binary: HashMap<String, Arc<BinaryOp>>, unary: HashMap<String, Arc<UnaryOp>> }`;
    `std::function_catalog()` assembles the standard one (C3, with
    `group`/`flatten`/`has_value` added by C4).
  - `choose_signature` as `signatures.py`.
- **Plan.** `Plan { nodes: Vec<Node> }`, `NodeId(u32)`, `Node { kind: NodeKind, output_type: NqlType }`.
  `NodeKind` has one variant per Python node class, edges as `NodeId`.
  `plan.add(kind, output_type) -> NodeId` runs the checks of that class's
  `__post_init__` (panics on violation). Children are always added before
  parents, so id order is a topological order. Nodes built and then not
  used (a step's donor, anything built before an error) stay in the
  vector, unreachable from the root.
- **Text forms.** `TypeFormatter` (alignment names A, B, … in first-seen
  order), `format_lqp(plan, root, &mut TypeFormatter)` (post-order from the
  root, `%N` is the position in that walk; iterative, not recursive),
  `format_ast`, `format_error` (message + snippet): all as Python writes
  them, except the rules of "Departures" below.
- **Depth.** The parser limits the AST's depth (decision 5): no AST deeper
  than the limit is ever built, so every recursive pass after it (AST
  text, builder, type spans, `Drop`) has a bounded stack. The CLI and the
  tests run a query on a thread with a 64 MB stack; `nql-wasm` links with
  an 8 MB stack. A test builds a query at the limit for each recursive
  construct (struct, dot, bracket, binary, unary, pipe, list) and runs
  every stage on it in a debug build.
- **Spans per node** (builder): a `Vec<Option<Span>>` indexed by `NodeId`.
  The builder's `Call` ports `_visit_call` exactly: `_argument_inputs`
  (the `to`/`it` given to `apply_argument`), the set of nodes that had a
  span before the call, and `_CallSpanVisitor`, which walks from the
  function's result giving the call's span to every node without one,
  not entering nodes in that set. Recording a given argument's struct and
  binder (`_built`), `function_spans` and the "must be a struct" error are
  the builder's. `implicit_conversion` returns an owned `Conversion`;
  anything a function reads through `call.plan()` is cloned before
  `call.add`.
- **Executor.** Evaluates the nodes reachable from the root in id order
  into a `Vec<Option<Value>>`; each node's value is computed from its
  children's. The per-node functions are `executor.py`'s. Operators apply
  pointwise as `per_element` does: an error operand wins over a null one,
  and a whole list that is null or an error against a list gives that
  value; for a `takes_nulls` op (`_logical`) the executor zips lists, and
  where only one side is a list gives the error, else null, without
  calling the kernel.
- **`describe`** (`nql-cli`, also used by `nql-wasm`'s tests): Python's
  `describe` in `python/tests/planner/snapshot/__init__.py`, one function
  per stage in its own file (`describe/{ast,plan,result}.rs`), so chunks
  extend it without editing each other's files. The plan text is
  formatted before the type, so alignment names follow plan order. Indents
  as `textwrap.indent`: a blank line stays empty.

## Chunks

Each chunk is one Sonnet coder in its own worktree, reviewed by a Fable
reviewer when it lands. "After" names the chunks it needs.

| Chunk | Delivers | After | Checked by |
| --- | --- | --- | --- |
| C0 corpus | `python/tools/export_corpus.py` writing `rust/corpus/corpus.json` (done) | | its test |
| C0b skeleton | The module tree; `span.rs`, `error.rs`; `Value`, `LiteralForm`, `format_float`, `format_literal`; `nql-cli` with `describe` (query section) and stage files; dependencies | | builds with and without features; unit tests of `format_float`, `format_literal` |
| C1 syntax + harness | `syntax/`; `describe` `ast:` / `parse error:`; `nql conformance` | C0b | AST and parse-error sections of every corpus snapshot |
| C2 types + plan nodes | `types/`, catalog interfaces (type, schema, function incl. `ListFunction`, `Call`, `AggregateFunction`), `plan/` nodes with their checks, `TypeFormatter`, `format_lqp` | C0b | Unit tests on hand-built types and plans |
| C3 std types, operators, aggregates | `std/`: default type catalog, every operator and aggregate of `builtins.py`/`declarations.py` with typed kernels, `std::function_catalog()`; reading `corpus.json` catalogs | C2 | Unit tests; each corpus catalog's values conform to their types |
| C4 builder | Scope, builder for every construct, `Call` for list functions, `group`/`flatten`/`has_value` in `std`, spans per node; `describe` `type:`, `plan:`, `annotation error:`, `unsupported:` | C1, C2, C3 | Type and plan of every snapshot |
| C5 executor | `exec/`; `describe` `result:` / `execution error:` with Python's JSON text | C2, C3 (plans by hand), C4 for the corpus | Results of every snapshot |
| C6 tooling + generated queries | `tooling/` (plan graph, type spans, schema display); `nql outcomes`; `python/tools/rust_diff.py` generating queries with `querydiff.py`'s generators and comparing Python's outcomes with Rust's | C4, C5 | Generated-query diff counts |
| C7 nql-wasm + playground | `nql-wasm` with the bridge's `run_nql`, `nql_check`, `describe_schema` results; `web/` loading it in place of Pyodide; playground snapshot test and smoke test | C5, C6 | `npm test`, the playground snapshot, the smoke test |

Waves: C0b; then C1 ∥ C2; then C3 (∥ C1 if still running); then C4 ∥ C5; then C6; then C7.

## Chunk plans

### C0: corpus export (done)

`python/tools/export_corpus.py` writes `rust/corpus/corpus.json`:
`{"catalogs": {name: [{"name", "type", "value"}]}, "families": [{"test", "catalog", "queries"}], "equivalences": {NAME: [[q1, q2], ...]}}`.

- Catalogs `university`, `optional`, `casts` (the `build_*_catalog`s) and
  `sample` (`web/python/sample_catalog.py`).
- A type is `{"element": E, "cardinality": [{"alignment": A, "optional": b}], "optional": b}`,
  `E` = `{"primitive": "int"}` or `{"struct": [{"name", "type"}]}`.
- An alignment `A` is a string that identifies one alignment within a
  catalog: its `CatalogEntry` path, then `path#2`, `path#3`, … for further
  distinct alignments with the same path (the `casts` and `optional`
  catalogs make one per axis). Two axes with the same string share one
  alignment; the origin is the string without `#N`.
- A value is JSON, read by its type: a float is `{"float": x}` (or
  `"inf"`, `"-inf"`, `"nan"`), so a struct field named `float` is not
  confused with it; ints of any size are JSON integers (one is 2^53 + 1).

### C0b: skeleton

The shared items of "Shared design" that more than one chunk uses, so C1
and C2 do not both write them: the module tree (`syntax/`, `types/`,
`plan/`, `exec/`, `std/`, `tooling/` behind features, each a `mod.rs`),
`syntax/span.rs`, `error.rs`, `types/value.rs` (`Value`, `LiteralForm`,
`format_float`, `format_literal`, and `py_repr_str`: Python's `repr` of a
str, with `isprintable` for non-ASCII), `syntax/error_format.rs`
(`format_error`, `format_snippet`, as `error_format.py`), the
dependencies (`lalrpop`, `serde_json`), and `nql-cli` with `describe`
writing the `query:` section and empty stage files.

### C1: syntax and the harness

Ports `parser.py`, `grammar.lark`, `ast.py`, `ast_format.py`.

- **Lexer**: hand-written, an iterator the lalrpop parser pulls (an
  external lexer), so an error is found where Lark finds it: a later bad
  character is not reported before an earlier unexpected token.
  Terminals as `grammar.lark`'s, with Lark's `common` definitions:
  `INT: DIGIT+`, `DECIMAL: INT "." INT? | "." INT`,
  `FLOAT: INT _EXP | DECIMAL _EXP?`, `_EXP: ("e"|"E") ["+"|"-"] INT`,
  `ESCAPED_STRING: "\"" /.*?(?<!\\)(\\\\)*?/ "\""` (no newline inside:
  `"a⏎b"` is `unexpected character '"'` at the opening quote), longest
  match with backtracking (`1e` is `INT` then `IDENT`), `!=` over `!`,
  `//` over `/`, `=>` over `=`, `??`, `--` comment to end of line.
  Whitespace is Python's `\\s` / `str.isspace` set (U+001C–U+001F, U+0085,
  U+00A0 and Unicode spaces), not Rust's `is_whitespace`; so is
  `source.strip()` for "empty input".
- **Keywords** (decision 3), a rule on the token stream alone:
  `and`/`or` are keywords only when the previous token can end an
  expression (`IDENT`, a literal, `true`, `false`, `)`, `]`, `}`, `!`),
  otherwise `IDENT` (so `and`, `[and, or]`, `x and and`, `or(1)`, `{and}`,
  `x | and => and` parse, as in Python). `not` also lexes as `IDENT`
  after `+ - * / // % ??` or a comparison token (`x + not`, `x = not`,
  `- not`, as in Python). Any of the five words lexes as
  `IDENT` when the previous token is `.`, or when the next character
  past whitespace and comments is `:`. So `{x: 1}.not`, `{and: 1}` parse,
  as in Python, and `{not: 1}`, `{true: 1}`, `f(not: 1)` parse too
  (Python: parse error).
- **Text escapes** (decision 4), as `ast.literal_eval` decodes them:
  `\\` `\'` `\"` `\a` `\b` `\f` `\n` `\r` `\t` `\v`, octal `\o` `\oo`
  `\ooo`, `\xHH`, `\uHHHH`, `\UHHHHHHHH`, `\N{NAME}` is a parse error
  `unsupported escape \N{...}` (departure), octal up to `\777` (U+01FF), an unknown escape is kept as
  written (`"\d"` is backslash, `d`), backslash-CR is a line
  continuation (nothing). A bare CR or a NUL inside a literal is a parse
  error `invalid character in text literal` (Python crashes). A
  malformed `\x`/`\u`/`\U` or a code point that is a surrogate or past
  U+10FFFF is a parse error `invalid escape in text literal` spanning the
  literal (Python crashes or holds a lone surrogate; departure).
- **Int literals** beyond 64 bits are a parse error `integer literal out of
  range` spanning the literal (decision 7).
- **Grammar**: `grammar.lalrpop` with the same rules and precedence as
  `grammar.lark`; built by `lalrpop` in `build.rs`; no conflicts. The
  transformer's actions (keyless field naming via `implied_name`,
  rejecting `it` as a field name and as a function name — not as a binder —
  the span rules of `_meta_span`, `_span_from`, `suffix_span`) are ported
  exactly. As Lark runs its transformer after the whole parse, an action's
  error (`it`, a keyless field without a name, an int out of range, an
  invalid escape) is recorded, not raised: the first in post-order is
  raised only once the parse succeeds.
- **Depth limit** (decision 5): every AST node stores its depth (1 + its
  deepest child's; parentheses add none). An action whose child already
  has depth 256 records a parse error `expression nested too deeply` and
  returns a placeholder leaf, dropping the children, so no deeper AST
  exists; the error, spanning the node whose action hit the limit, is
  raised as above. Every action tolerates a placeholder child
  (`_span_from` treats it as a leaf). Tests: at the limit, limit + 1 and
  100,000 deep, for every recursive construct.
- **Parse errors**: messages and spans of `parser.py`:
  `unexpected token 'x' at line L, column C`, `unexpected character 'x' at ...`,
  `unexpected end of input at ...`, `empty input`; the token's text and
  character written with `py_repr_str`; line and column count `\\n` only.
- **`format_ast`** as `ast_format.py`, a literal by `format_literal` of
  its parsed value (`007` is `literal 7`, `1.e3` is `literal 1000.0`).
- **`describe`**: the `ast:` or `parse error:` section.
- **`nql conformance [--stages ast,type,plan,result]`** reads `corpus.json`
  and every `python/tests/planner/snapshot/__snapshots__/*.ambr`. Format
  (syrupy, no escaping): `# name: test_x[...]` at column 0, then the body
  lines, each two spaces plus the text (a blank line is two spaces), the
  first and last body lines `'''`, then `# ---`. Each family's queries are
  found in its test's file by rendering the `query:` section from the
  corpus query (Python's rule: one line, or `query:` then the indented
  text) and matching the body's start; the name line is not used. For
  each query it computes Rust's description and compares stage by stage:
  `ast` (the `ast:`/`parse error:` section), `type`, `plan`
  (`annotation error:`/`unsupported:` count there), `result`
  (`result:`/`execution error:`). Outcomes per stage: matched; differing
  (also when the section names differ, or Rust has a section Python
  lacks); not yet (Rust does not produce the stage yet); not applicable
  (neither has a section, the query having ended earlier). "Not yet" is
  per stage, never per query: for an implemented stage a section on one
  side only is differing. Departure rules
  (`nql-cli/src/rules.rs`) rewrite Python's text first. It prints per
  stage matched / differing / not yet, and writes each difference (query,
  Python text, Rust text) to `rust/target/conformance/<stage>.txt`.

### C2: types and plan nodes

Ports `types/*.py`, `catalog.py`, `types/catalog.py`,
`functions/signatures.py`, `functions/kernels.py` (declarations only),
`functions/catalog.py`, the `ListFunction`/`Call`/`AggregateFunction`
parts of `functions/declarations.py`, `planner/lqp/__init__.py`,
`planner/lqp/visitor.py` (slots, for the plan text and later the plan
graph), `planner/lqp/format.py`.

- As "Shared design". Every check of every `__post_init__` is ported,
  with the same message, as an `assert!`.
- `format_lqp` writes `literal` values by `format_literal`, and
  `scan "name"` with double quotes (Python: `scan 'name'`, by rule).
- `AggregateFunction::build` needs the builder's `Call`; C2 writes it
  against the trait and tests it with a mock `Call`.
- Unit tests build types and plans by hand: each node's check fires on a
  broken node (`#[should_panic]`), and `format_lqp` output on a plan equal
  to a corpus snapshot's (copied from `test_aggregates.ambr`).
- Builds without features: nothing here uses `std`.

### C3: std types, operators, aggregates

Ports `types/default_catalog.py`, `functions/builtins.py` (operators and
aggregates; not `group`/`flatten`/`has_value`), the `ScalarAggregateFunction`,
`CountFunction`, `SingleFunction` parts of `functions/declarations.py`, and
the corpus catalog reader. All in `std/` (feature `std`), written against
the core interfaces as an outside catalog would be.

- `std::types`: `INT`, `FLOAT`, `TEXT`, `TIMESTAMP` primitives,
  `DefaultTypeCatalog` (`literal`: int → `Int`, float → `Float`, text →
  `Text`), the implicit `int -> float` conversion (exact `i64 as f64`
  rounding to nearest, as Python's `float(int)`).
- `std::operators`: every `BINARY_OPS` / `UNARY_OPS` entry with the same
  signatures in the same order. Each kernel gets present, non-error
  scalars of its parameter types and panics on anything else (Python's
  `_typed` assertion). Arithmetic: checked `i64` (`integer overflow`);
  `//` is declared for ints only, floored (`7.5 // 2` stays an annotation
  error); `%` is floored for ints (`x % -1` is `0`, `i64::MIN % -1`
  included: use `wrapping_rem`) and for floats by CPython's algorithm:
  `m = fmod(a, b)`; if `m != 0` and its sign differs from `b`'s, `m += b`;
  if `m == 0`, `m = copysign(0.0, b)` (`-4.0 % 2.0` is `0.0`, `4.0 % -2.0`
  is `-0.0`, `5.0 % -inf` is `-inf`);
  `division by zero` / `modulo by zero` messages; `i64::MIN // -1` and
  `-i64::MIN` overflow; int `/` int is Python's true division, correctly
  rounded from the exact ints (exact when both fit in 2^53, otherwise
  computed exactly, e.g. with `i128`/u128 long division and round-half-even);
  float ops as IEEE (`1.0 / 0.0` cannot occur: `division by zero`).
  Comparisons on ints, floats; `=`/`!=` also on text and bool. `and`/`or`
  have `takes_nulls` and a kernel deciding on null/error operands as
  `_logical` does for scalars (the executor walks lists).
- `std::aggregates`: `ScalarAggregate { name, signatures, optional_result, takes_error_elements }`
  with `signature_for` exactly as `ScalarAggregateFunction.signature_for`
  (messages included), `Count`, `Single`, and the folds of `builtins.py`:
  `count` (any elements), `single` (`single needs exactly one element, got N elements`),
  `sum` (left to right, from `0` / `0.0`; for ints the result checked, not each step), `min`/`max`
  (by `<`/`>` as Python's `min`/`max`: the first of equal elements, NaN by
  order; `null` on empty), `avg` (float, sum left to right then `/ len`;
  `null` on empty), `any`/`all` (`_fold_logical`).
- `std::function_catalog()`: the `FunctionCatalog` with the operators and
  each aggregate wrapped in core's `AggregateFunction`; C4 adds `group`,
  `flatten`, `has_value`.
- `serde_json` with `float_roundtrip`.
- `std::corpus`: `load_catalogs(&str json) -> BTreeMap<String, SchemaCatalog>`
  reading `corpus.json` as C0 describes (alignment strings: one
  `Alignment` per distinct string per catalog, origin the path without
  `#N`; values read by their type; a struct's JSON object gives the fields
  in type order).
- Tests: each corpus catalog's values conform to their types (a
  `conforms(value, type)` check ported from
  `tests/type_checked_executor.py`, kept in `std` for C5's checked
  executor too); kernel tests against values computed with `python3`
  (floored division and mod signs, the float `%` cases above with an
  infinite or NaN dividend, int `/` above 2^53, overflow, `sum([-0.0])`
  is `0.0`);
  `signature_for` messages; `choose_signature` with the real catalog.

### C4: builder

Ports `planner/scope.py`, `planner/lqp/builder.py`, `planner/arguments.py`,
and `GroupFunction`, `FlattenFunction`, `HasValueFunction` of
`functions/declarations.py` (into `std`, registered in
`std::function_catalog()`).

- `plan/scope.rs`: frames as `scope.py` (`Context`, `OutputFrame`,
  `InputFrame`, `InputField`, `BoundNameFrame`, `SchemaFrame`), `resolve`,
  `bound_name`, `innermost_bound_*`. Python's scope is an immutable tuple
  passed down; Rust may keep it as a persistent value (a `Vec` cloned on
  `enter`/`push`, or `Rc` frames) where a stack would need care with
  `OutputFrame` being changed in place while siblings are visited. The
  owner decided "one stack"; the coder may use a value-like scope if a
  stack makes `apply_argument` (which enters a scope inside a call)
  awkward, and records which.
- `plan/builder.rs`: `Builder::new(&SchemaCatalog, &FunctionCatalog, &dyn TypeCatalog)`,
  `build(&Expr) -> Result<(Plan, NodeId), NqlError>`, with `lqp_of(AstId)`,
  `type_of(AstId)`, `source_span(NodeId)` kept for tooling. Every visit,
  check and message of `builder.py`, in the same order, so the same
  error is raised first. `_field_accesses` keyed by `(NodeId, field)`.
  `_built` keyed by `AstId` (asserting "AST node built twice"). The `Call`
  implementation as "Shared design" says (spans, `_argument_inputs`,
  `_CallSpanVisitor`).
- `bind_arguments` and `_default_argument` from `arguments.py`
  (synthesized nodes get `AstId::SYNTHETIC`).
- `describe/plan.rs`: `type:` and `plan:` (plan formatted first with one
  `TypeFormatter`, then the type), or `annotation error:` /
  `unsupported:` with `format_error`. C4 adds the plan, root and catalog
  to `Describing` for C5. A port of `tests/plan_checks.py`'s `check_plan`
  runs on every plan the corpus builds (in the harness, not in
  `describe`'s output).
- `resolve` returns `Node(id) | InputField(producer, field) | Catalog(name)`;
  the builder adds a fresh `ScanNode` for every catalog lookup (one scan
  per reference, never cached: the plan text shows each). Lookups that
  read a node's type take `&Plan`.
- `Binder` and every `Struct` carry an `AstId`: `_record_binder` and a
  given function argument's struct are recorded in `_built` outside
  `visit`; "built twice" is asserted in `visit` only and skips
  `AstId::SYNTHETIC`.
- `Call::add` does not go through the `_field_accesses` cache (`group`
  builds its own `FieldAccessNode`s; a later read builds another).
- Messages with `{name!r}` use `py_repr_str`; `singleton_message` is
  ported with its suffix.
- `check_plan`: C4 ports the span check (`0 <= start < end <= len` in code
  points) and the minted-alignment check, over nodes reachable from the
  root only; C6 adds the plan-graph check.
- The harness catches a panic per query and counts it as differing.
- Checked by the harness: `type` and `plan` stages on the whole corpus.

### C5: executor

Ports `exec/executor.py` into `exec/` (feature `exec`).

- `Executor::new(&SchemaCatalog).execute(&Plan, NodeId) -> Result<Value, ExecutionError>`:
  the nodes reachable from the root, in id order, into a
  `Vec<Option<Value>>`; then the first error in the result
  (`first_error`, walking struct fields in type order and list elements
  in order) is raised. Every helper of `executor.py` (`_apply_per_row`,
  `_field_access` by field index from the producer's type, `_project`,
  `_lift`, `_filter`, `_group_by` with `_frozen` keys and
  `_group_dropped_fields` (keys compare with `0.0` and `-0.0` equal, the
  group showing the first key seen; NaN keys: decision 10), `_concatenate_axes`, `_flatten`, `_aggregate`
  with `takes_error_elements`, `_coalesce`, `_has_value`,
  `_assert_present`) with the same semantics; `per_element` for
  operators and casts as "Shared design" says.
- A checked mode (as `tests/type_checked_executor.py`) asserting each
  node's value conforms to its type, used by the harness.
- Operators pointwise: the first error operand, left then right, wins
  over a null one (`error_among`), also in `takes_nulls` kernels.
- Hand-built tests of `_coalesce`/`_has_value` with a whole-list error or
  null on either side.
- `describe/result.rs`: a hand-written writer walking value and type
  together (field names from the type; serde_json's pretty printer writes
  `1e16` and refuses NaN): `result:` with Python's
  `json.dumps(result, indent=2, sort_keys=True)` text (a struct as an
  object whose keys are its field names sorted by code point; floats by
  `format_float`, `Infinity`, `-Infinity`, `NaN`; ints as integers;
  `ensure_ascii` escaping), or `execution error:` with the message.
- Tests on hand-built plans first (built with C2/C3 types and
  operators), then the `result` stage on the corpus once C4 lands.

### C6: tooling and generated queries

Ports `tooling/plan_graph.py`, `tooling/type_spans.py`,
`tooling/schema_display.py` into `tooling/` (feature `tooling`, which
enables `serde_json` with `preserve_order`), adds `nql outcomes` and the
comparison with Python on generated queries.

- `tooling::plan_graph(plan, root, spans, &mut TypeFormatter)`,
  `tooling::typed_spans(&Expr, &Builder) -> Vec<(Span, NqlType)>`,
  `tooling::describe_schema(&SchemaCatalog)`, `tooling::describe_type(name, &NqlType, &mut TypeFormatter)`:
  JSON values with Python's dict insertion order (node: `id, kind,
  detail?, zip_depth?/depth?, type, alignments, type_tree, span?`; type
  tree: `name, type, optional, axes, fields?`), optional keys omitted,
  never null; node ids the `%N` of the text plan (`plan::post_order`).
- `ErrorKind::Unsupported` is an annotation error to every outside
  consumer (querydiff's `["error", …]`, the bridge's `kind: "annotation"`),
  as Python's `UnsupportedError` subclasses `AnnotationError`.
- `nql outcomes QUERIES.json OUT.json`: for each `[catalog, query]` pair
  (`querydiff.py generate`'s format), the outcome as `querydiff.py`'s
  `outcome` gives it: `["parse", text]`, `["error", text]`,
  `["ok", type, plan, hovers, graph, value]`, `["crash", msg]`,
  `["timeout"]`. Formatters as `outcome` uses them: one formatter for the
  hovers (`[["[s:e]", type], …]`) and then the root type; `format_lqp` with
  a fresh one; the graph with a third, written as
  `json.dumps(graph, sort_keys=True)` (recursive key sort, `", "`/`": "`
  separators, `ensure_ascii`). The value is Python's `repr` of the result
  (struct as a dict in type order, `True`, `None`, `nan`, str by
  `py_repr_str`) or `run-time error: message`. Queries run in chunks in
  worker subprocesses (`nql outcomes` re-spawns itself per chunk), so a
  stack overflow or abort loses one chunk, which is retried query by
  query; output is written per chunk and resumable.
- `python/tools/rust_diff.py` imports `all_queries`, `run` and
  `compare_outcomes` from `querydiff.py`, runs Python and `nql outcomes`
  on the same queries, applies the literal rule to Python's plans and
  graph-free parts, and classifies:
  - **64-bit departures** by a Python oracle: Python re-run with its int
    kernels and literals wrapped to flag any operand, result or literal
    outside i64; Rust's outcome on a flagged query must be `integer
    overflow` or the literal's parse error.
  - `parse -> parse` split into same span / different message,
    different span, and the decision-3 patterns.
  - `crash` on either side its own bucket.
  - every other change by kind and differing part, as `compare_outcomes`.
  Two numeric runs: querydiff's literals, and the same with `10^400`
  replaced by `9223372036854775807`. Default 5000 + 2000, seed 1, and a
  larger run.
- The plan-graph check of `check_plan` joins the harness.

### C7: nql-wasm and the playground

- `nql-wasm` (wasm-bindgen, pinned `=X.Y.Z` with the matching
  `wasm-bindgen-cli` installed by `cargo install --locked`; one
  `--target web` build used by the browser and by Node through
  `initSync`): a `Session` built from a catalog's `corpus.json` entry,
  with `run(query)` + `run_facts(query)` (`run_nql`'s result: the
  result or error, then the optional plan graph and result type),
  `check(query)` + `check_spans(query)` (`nql_check`'s: the error, then
  the hover spans) and `schema()` returning what the Python bridge's
  `run_nql`, `nql_check` and `describe_schema` return.
  Contract: optional keys (`detail`, `zip_depth`, `depth`, `span`,
  `shape`, `fields`) omitted; `error.span`, `error.snippet`,
  `check.error`, `check.spans` `null` per `types.ts`; results written by
  a hand-written `Value` → `JsValue` walk with the type: an int is a
  Number when |n| ≤ 2^53 − 1, else a `BigInt`; floats Numbers (NaN and
  infinities included); struct objects in field order. Stack: 8 MB
  (`rust/.cargo/config.toml`, `-zstack-size`); the depth test at the
  limit runs in the wasm build under Node.
- Panics: the JS wrapper catches a trap, reports it as the playground
  reports a failed query, and re-instantiates the module before the next
  call. What a query needs is one call (`run`: `{ok, result, plan}` or the
  error; `check`: `{error, spans: null}`) and each optional fact another
  (`run_facts`: `plan_graph`, `result_type`; `check_spans`; `schema`), so a
  trap in a fact leaves that fact out (a run without `plan_graph` and
  `result_type`, `spans: null`, `schema: null`), as the Python bridge did,
  and the instance is rebuilt before the next call.
- `web/`: `lib/nqlCompilerClient.ts` loads the wasm glue by dynamic
  `import()` behind the same `CompilerRuntime`, over the sample catalog
  (from `rust/corpus/corpus.json`, staged); `scripts/nqlNode.mjs`'s
  `loadNql` (`run`, `describe`, `schema`, failures) runs on wasm;
  `stage-assets.mjs` builds the wasm and stages it and its glue in
  `public/` under a content-hashed name; `tour-results.mjs` runs on it;
  `app/api/python/route.ts` and `lib/.generated/pythonRuntime.ts` go;
  `app/api/health/route.ts`, `Playground.tsx`'s loading text,
  `web/AGENTS.md`, `web/README.md` follow. Tests that call Pyodide
  directly (`result-json`, `query-check`, `examples`,
  `tour-recording`) take the bridge.
- The playground snapshot test runs both bridges, through one interface
  `{run(catalog, query), check(catalog, query), schema(catalog)}`: the
  Pyodide one (Pyodide kept as a devDependency, Python staged for tests
  only) keeps `t.assert.snapshot`; the wasm one compares each query's
  block with the committed entry after the literal and scan rules
  (applied to `plan` blocks' `%N = literal …` and `%N = scan '…'` lines,
  by a Python-repr reader exported from `nql-wasm`), with a committed
  list of divergent queries (the 64-bit ones). The test's entry names
  and order need each family's Python variable name and the definition
  order of families and equivalences: `export_corpus.py` adds them.
- Checked by: `npm test`, `npm run typecheck`, `npm run build`, and the
  smoke test (throwaway config, `web/AGENTS.md`); load time measured, the
  Pyodide number on the commit before C7. CI and deploy are left as they
  are; the report lists what they need (a Rust toolchain, the wasm target
  and wasm-bindgen CLI in the `web` and `deploy-web` jobs, `rust/` in the
  `changes` classification).
- Checked, no change needed: `web/` has no CSP and no auth middleware
  (the design doc's "auth-gated route" is not true today).

### C6/C7 amendments (plan review round 2)

These override the two sections above where they differ.

- **Strict raw comparison.** The snapshot test also compares the raw
  `run`, `check` and `schema` values of Pyodide and Rust
  (`tests/support/strictCompare.mjs`): same type, `Object.is` equality
  (so `-0`, NaN and bigint vs number differ), same keys in the same
  order, plain objects only. The snapshot text alone cannot see these.
- **Cache header.** `/nql/*` is served `Cache-Control: immutable`
  (hashed names).
- **Glue instances.** Every glue import after the first takes a fresh
  URL, so each compiler and each rebuild has an instance of its own.

- **Absent values.** `plan_graph` and `result_type` are omitted when they
  cannot be computed (Pyodide gives `undefined`); `check.spans` and
  `schema` are `null`. A null inside a result is JS `null`. The snapshot
  renderer and `loadNql` treat `null` and `undefined` alike for `span`,
  `snippet` and absent facts.
- **Recovery after a trap.** The wrapper re-imports the glue module under
  a fresh URL (browser and Node) and rebuilds the `Session` from the kept
  catalog JSON; a test forces a panic and then runs a query. `check`
  returns `{error: null, spans: null}` and logs on a trap; `run` throws,
  which `Playground.tsx` shows as an execution error. A JS `RangeError`
  (the engine's native stack) is handled as a trap. The depth-limit
  queries also run in the smoke test (Chromium).
- **Hashed asset names** reach the client through a generated module of
  URLs; the glue is loaded by `import(/* webpackIgnore: true */ url)` and
  given the wasm URL explicitly. `stage-assets` runs cargo from `rust/` so
  `.cargo/config.toml` applies. `compilerBridge` and the Pyodide loader
  move to test-only modules, staged only by the tests (`pretest`), so the
  build and deploy need no Python.
- **Snapshot test, wasm run.** The graph's literal `detail` needs no rule
  (`_nql_literal` is `format_literal`). Each listed divergent query states
  its expected Rust outcome kind; the test fails when a listed query
  matches, so the list cannot go stale. Struct objects are built with
  `Object.fromEntries` semantics (a field `__proto__` stays a field).
- **C6 oracle.** Python's run in its own guarded function returning
  `(outcome, flags)`: literals flagged at parse time, kernels (and the
  `sum` fold per step) wrapped. A flagged literal query must be a Rust
  parse error; a flagged arithmetic query must be `ok` with type, plan,
  hovers and graph equal to Python's and only the value
  `run-time error: integer overflow`; a flagged query where Python raises
  another run-time error first is its own bucket. The rules touch only the
  `plan` part. `nql outcomes` writes `[catalog, query, outcome]` rows,
  `["timeout"]` from a 10 s watchdog killing the chunk worker; the
  `error: …` value branch of `outcome` is unreachable in both.
- **Corpus order.** `export_corpus.py` gains each family's Python variable
  name and one definition order across families and equivalences (the
  test iterates `vars(queries)`); C0's format changes accordingly.

## Departures from Python

Rules the harness applies to Python's text before comparing, and
departures counted by query. Each is in the decisions log.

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

1. **Harness reads the `.ambr` snapshots directly.** Options: a JSON
   export of each query's description (the plan's "corpus as JSON"), or
   the syrupy files. Chosen: the `.ambr` files, which already hold the full
   description; the JSON export carries only catalogs, families and
   equivalences. Depends: the harness.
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
8. **Corpus alignments** are named `path`, `path#2`, … in `corpus.json`,
   since the test catalogs make several alignments with one path.
9. **Coding starts after review round 2.** Round 2's findings were
   narrow and their fixes are the reviewer's own wording; round 3 ran
   while C1 and C2 were coded, its findings sent to the coders.
10. **NaN group keys.** Python groups NaN keys by object identity (one
    NaN broadcast to every row is one group; NaNs computed per row are
    separate groups), which Rust cannot reproduce. Options: NaN never
    equal, or all NaN keys one group. Chosen: all NaN keys are one group,
    as SQL's `GROUP BY` does; a language question for the owner. No corpus
    catalog holds NaN and querydiff makes none, so it shows only on
    hand-written probes.
11. **C6 outcome values**: querydiff records Python's `repr` of a result
    (dict keys in type order, `True`, `None`, `nan`); `nql outcomes` writes
    that form too.
12. **C7 snapshot test, both bridges.** As the design doc asks; the wasm
    run compares by rule against the committed snapshot rather than its
    own snapshot file, so one committed snapshot stays Python's.
13. **The wasm is served as a static asset** under a content-hashed name,
    not through a route as the design doc says: a route would put the
    binary in the worker bundle and lose streaming compilation.
14. **`exec` enables `std`.** The checked executor needs `conforms`, which
    lives in `std`. A core that runs plans without `std` would move
    `conforms` to core; left for the real port.
15. **The builder's scope is a value**, a persistent `Rc` list whose
    output frame is shared and grows in place as Python's does, not the
    one stack the design doc decides: `apply_argument` enters a scope
    inside a call, which a stack makes awkward. Depends: C4.
16. **`sum` of ints checks only the result** (an `i128` accumulator), so
    `[MAX, 1, -1]` is `MAX` as in Python; a found by review.
17. **Unicode version.** `py_isprintable` uses the `unicode-general-category`
    crate (Unicode 16); Python 3.13 uses 15.1, so ~1000 newly assigned code
    points are written raw in Rust's `unexpected character` message and
    escaped in Python's.
18. **Line breaks inside a text literal** other than `\n`: only U+0085,
    U+2028 and U+2029 are written raw by `format_literal` (JSON style);
    Python's `repr` escapes them, and `describe`'s indent then splits the
    AST line differently. 1–2 in 50,000 generated queries; left as a departure.
19. **A panic inside a stage traps the call it is in.** `panic = "abort"` has
    no `catch_unwind` in wasm. So the optional facts are computed in calls of
    their own (`run_facts`, `check_spans`, `schema`), which the wrapper lets
    fail: the fact is left out (or `schema` and `spans` are `null`) where
    Python's bridge returned `None`, the result or error of the query is
    kept, and the wrapper rebuilds the instance. The facts' calls parse and
    build the query again (cheap next to running it). A panic in the run
    itself still throws, as an execution error. Such a failure is a bug the
    corpus did not find.
20. **`corpus.json` gains `name` per family and top-level `order`**
    (`export_corpus.py`); the test reads queries and catalogs from it for
    both bridges.
21. **Catalog text is sliced from `corpus.json`, not re-serialized**
    (`web/scripts/corpusCatalogs.mjs`): a JS number loses the `casts`
    catalog's 2^53 + 1.
22. **The literal rewrite lives in the library** (`nql::syntax::pyrepr`) so
    the harness and the wasm export share it.
23. **wasm-bindgen `=0.2.130`**, profile `wasm` (opt-level `s`, LTO, no
    wasm-opt, which is not installed). The struct nesting limit is 127
    levels in queries (a struct adds two AST levels).
## Notes for later chunks (from plan reviews)

- C3: `//` is ints only; `%` floored for ints and floats (CPython's algorithm); `i64::MIN // -1`, `-i64::MIN` are `integer overflow`;
  int `/` int is correctly rounded from the exact ints (not
  `a as f64 / b as f64` above 2^53); `min`/`max` by comparison, so NaN
  depends on order; `sum` left to right.
- C4 owns the plan fields on `Describing`; C5 reads them.
- C5: group keys: `0.0` and `-0.0` one group, all NaN keys one group (decision 10). Result JSON
  is `json.dumps(indent=2, sort_keys=True)`: keys sorted by code point,
  `ensure_ascii` (`\uXXXX`, surrogate pairs), `[]`/`{}` for empties,
  `Infinity`/`NaN`.
- C7: ints above 2^53 must not pass through JS numbers.

## Results (measured)

Corpus conformance, `cargo run --release -p nql-cli -- conformance`
(1368 queries, 0.2 s), after C4. The corpus holds only 4 parse errors, no
non-ASCII, tab or CR, and 3 multi-line queries, so the lexer, parse
errors and snippets rest on the generated-query comparisons below:

| Stage | Matched | Differing | Not applicable |
| --- | --- | --- | --- |
| ast (incl. parse errors) | 1368 | 0 | 0 |
| type | 1011 | 0 | 357 |
| plan (incl. annotation / unsupported errors) | 1362 | 0 | 6 |
| result (incl. execution errors) | 1011 | 0 | 357 |

Two corpus queries match only through the int-literal departure rule.

Parse comparison, `python/tools/parse_diff.py` (random tokens, grammar
built, mutations; every rule checks both sides' error token, position and
the source there; unclassified differences printed and failing):

| Category | 150,000 queries, seed 7 | 50,000, seed 4 |
| --- | --- | --- |
| identical | 146,013 (25,529 parse in both) | 48,576 (8,419) |
| keyword before `:` (decision 3) | 2,593 | 902 |
| `=>` one token (decision 3) | 571 | 203 |
| `x.1` split (decision 3) | 399 | 161 |
| text escapes (decision 4) | 161 | 66 |
| keyword prefix of a name, `1 andy` (decision 3) | 136 | 41 |
| int literal past 64 bits (decision 7) | 78 | 33 |
| keyword where only a name fits (decision 3) | 40 | 14 |
| raw line break in a literal (decision 18) | 5 | 0 |
| depth limit (decision 5) | 4 | 4 |
| unclassified | 0 | 0 |

Reviews by area (Fable), with the differential runs they made:

| Chunk | Rounds | Substantive findings | Evidence |
| --- | --- | --- | --- |
| C1 syntax, harness | 2 (+ classifier fix) | `[1,,]` accepted; panic on depth placeholder in a keyless field; `indent` not `textwrap.indent`; comparison driver not committed (all fixed) | ~150k generated and mutated queries, every BMP code point, depth probes to 2,000,000, 14 snapshot mutations |
| C2 types, nodes | 1 | none | line-by-line |
| C3 std | 1 (+ fix) | int `sum` checked each step (fixed) | 660,742 kernel cases against Python's kernels; 268,871 big-int divisions |
| C4 builder | 1 | none | ~255,000 queries (generated, mutated, templated): plans, errors, per-node spans, per-AST types |
| C5 executor | 1 (+ fix) | `format_float` tie fix broke 46 powers of two (fixed; 0 differences on 306,153 doubles) | 63,000 fuzzed result values against `json.dumps`; 3.2M doubles |
| C6 tooling, outcomes | 1 (+ fix) | stale chunk parts reused; a worker dying mid-line aborts the run (both fixed) | raw unsorted tooling JSON byte-identical to Python on 5,728 queries and 3 schemas |
| C7 wasm, playground | 2 (+ fixes) | rebuild counter per compiler; snapshot comparison blind to NaN/bigint/key order; a failing optional fact failed the call (fixed); then no NaN/bigint case compared, test helper shape (fixed) | strict raw comparison of both bridges on the corpus and ~200 probes; bundle scanned for Python |
Generated queries against Python (`python/tools/rust_diff.py`: querydiff's
corpus, university generator and casts numeric generator; Python with a
64-bit oracle; Rust `nql outcomes`). Each numeric run also with `10^400`
replaced by `9223372036854775807`. Before the `[1,,]` fix:

| Run | Queries | Identical | 64-bit, explained | 64-bit, unexplained | `=>` (decision 3) | keyword before `:` | `[1,,]` | Other |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 5000 + 2000, seed 1 | 9727 | 9537 | 180 | 0 | 8 | 1 | 1 | 0 |
| same, `10^400` replaced | 9727 | 9671 | 46 | 0 | 8 | 1 | 1 | 0 |
| 20000 + 5000, seed 3 | 27714 | 27183 | 521 | 0 | 8 | 1 | 1 | 0 |
| same, `10^400` replaced | 27714 | 27575 | 129 | 0 | 8 | 1 | 1 | 0 |

No crash or timeout on either side; types, plans (after the literal
rule), hovers and plan graphs identical on every query where both
succeed. Where Python raises another run-time error and Rust reaches
`integer overflow` first, the report counts it as explained (which error
is raised is the implementation's choice). Rust runs the larger set in
15 s, Python in 34 s (2 workers each).

### C7 (measured)

Playground snapshot, wasm against Python's committed snapshot
(`web/tests/playground-snapshots.test.mjs`, 1,487 query blocks and both
schema panels): 1,485 matched after the literal and scan rule, 2 divergent
and listed (the two `10^400` casts queries, a parse error in Rust), 0
failing. `npm test`: 329 pass. Wasm (`--profile wasm`, opt-level `s`, LTO):
831,291 bytes raw, 207,232 gzip (glue 14 KB, 4 KB gzip). Load time, cold
cache, `next start`, query typed and run until the first result is shown
(median of 3; throttled is 12 Mbit/s, 40 ms, 4x CPU slowdown):

| | Pyodide (base commit) | Rust wasm |
| --- | --- | --- |
| unthrottled | 4,357 ms (6.9 MB transferred) | 671 ms (0.5 MB) |
| throttled | 20,730 ms | 2,490 ms |

Final state (branch head): `cargo test --workspace` passes; `nql
conformance` 1368/1368 matching on every stage; `npm test` 336 pass, the
wasm bridge against Python's committed snapshot 1,485 matched + 2 listed
divergent (the `10^400` queries), raw values compared strictly with
Pyodide on 1,495 queries and both schemas; `npm run typecheck`, `npm run
build` and the smoke test (2 of 2, Chromium) pass.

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

- CI: a `rust` job (fmt, clippy, tests with and without features,
  conformance, the wasm build) and, in the `web` and `deploy-web` jobs,
  a Rust toolchain, the wasm target and `wasm-bindgen-cli 0.2.130`, a cargo
  cache, `node scripts/stage-test-assets.mjs` beside `stage-assets`, and
  `rust/`, `rust/corpus/` and `export_corpus.py` in the `changes`
  classification. `npm test` now needs cargo and `uv sync` for the
  Pyodide side.
- Before and after screenshots of the loading-text change are owed at the
  real PR (`web/AGENTS.md`).
- `wasm-opt` is not installed: size and speed with it, and with opt-level
  3, not compared.
- Depth-limit queries ran on V8 only (Node, Chromium), not Firefox or
  Safari.
- The three "ambiguous signature" builder messages cannot be reached with
  the default type catalog; no test with a custom type catalog covers them.
- A `TypeCatalog` is checked only when its constructor calls
  `check_type_catalog`.
- The plan doc's "generated list of snapshots Rust does not match yet"
  was not built: nothing is unmatched.
- Dev only: after Fast Refresh the glue counter restarts and may reuse a
  trapped instance; a deterministic schema trap is retried on each rebuild.
- The design doc says the Python sources are served by an auth-gated
  route; no auth exists in `web/`.
