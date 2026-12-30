# NQL docs

The docs are an [mdbase](https://mdbase.dev) collection: a folder of
Markdown pages whose frontmatter says what kind of document each one
is. `mdbase.yaml` marks the root of the collection, and `_types/` holds
the three types.

| Type | Folder | What a page of this type is |
| --- | --- | --- |
| [`language`](_types/language.md) | `language/` | A user-facing spec: what a query means. Its `status` says how much of the page `main` implements: `implemented`, `partial` (the page ends with "Not implemented yet") or `planned`. |
| [`implementation`](_types/implementation.md) | `implementation/` | An implementation spec: a decision that spans modules, an invariant, or the reason for one. What one class or function does is in its docstring. |
| [`direction`](_types/direction.md) | `directions/` | A direction doc: a dated design that guides upcoming work. Its `updates` lists the spec pages it will change. |

Every page also has a `title` and a one-line `summary`; the tables
below are made of them. A fact has one home: other pages link to it
rather than repeat it. Start with the two lists of invariants,
[of the language](language/invariants.md) and
[of the implementation](implementation/invariants.md).

## Language

### The model

| Page | What it says | Status |
| --- | --- | --- |
| [Language invariants](language/invariants.md) | The rules that hold across the whole language, one line each, with the page that explains it. | partial |
| [Data model](language/data-model.md) | A value is a primitive, a struct or a list, and values nest: a struct field can hold a list, and a list can hold structs or lists. | implemented |
| [Example data](language/example-data.md) | The `customer`, `order` and `product` tables that the pages' examples query. | implemented |
| [Primitives](language/primitives.md) | The primitive types `int`, `float`, `text`, `bool`, `timestamp` and `type`, their literals, and types as values. | implemented |
| [Structs](language/structs.md) | A struct is an ordered sequence of named fields; a struct literal `{…}` builds one, and each field sees the fields before it. | implemented |
| [Lists](language/lists.md) | A list `list(T)` holds elements of one type; a list literal `[e1, e2, …]` builds one, and a list of lists stays nested. | partial |
| [The enclosing context](language/enclosing-context.md) | An expression is evaluated once per row of its enclosing context `K`: the rows of the nearest step or function's struct argument around it. | implemented |
| [Names](language/names.md) | A bare name resolves nearest first, then the catalog, then the type names, and denotes the whole value it resolves to. | implemented |
| [`it` and binders](language/it-and-binders.md) | `it` names the current element of a step or function's struct argument; a binder `c =>` gives it another name that nested steps can reach. | implemented |

### Steps and the pipe

| Page | What it says | Status |
| --- | --- | --- |
| [Steps and paths](language/steps.md) | A step follows an expression: `.name`, `.{…}`, `.(…)` or `[p]`. Steps group from the right, and each is applied to the immediate elements of what it follows. `xs->step` applies a step to each element of a list and puts the results into one list. | implemented |
| [Field access](language/field-access.md) | `x.f` reads field `f` of a struct, or of each element of a list of structs; `a.b.c` is a path of such steps. | implemented |
| [Projection](language/projection.md) | `x.(e)` gives the value of `e` per element of `x`; `x.{…}` is the projection of a struct. | implemented |
| [Struct projection](language/struct-projection.md) | `x.{…}` is the projection `x.({…})`: one struct per element of `x`, which selects, renames and computes fields of the current element. | implemented |
| [Filter](language/filter.md) | `xs[p]` keeps the elements of a list for which the predicate `p` is true. | implemented |
| [Pipe](language/pipe.md) | `x \| e` evaluates `e` with the whole of `x` bound to `it`. | partial |

### Operators and functions

| Page | What it says | Status |
| --- | --- | --- |
| [Operators](language/operators.md) | The built-in operators and their types; an operator applies pointwise and takes at most one operand that is a list in each row. | implemented |
| [Operator precedence](language/precedence.md) | Which operators and constructs bind tighter, and how each level groups. | implemented |
| [Functions](language/functions.md) | A function is called by name; aggregates and list functions take a list as it is, and a struct argument is applied to what the function chooses. | partial |
| [Aggregates](language/aggregates.md) | `count`, `single`, `sum`, `avg`, `min`, `max`, `any` and `all` give one value from the immediate elements of a list. | partial |
| [Group](language/group.md) | `group(x, by: {…}, into: {…})` partitions the immediate elements of a list by a key and gives one row per group. | partial |
| [Flatten](language/flatten.md) | `flatten(x)` concatenates every list level of `x` beneath the enclosing context into one list. | implemented |

### Optional values and errors

| Page | What it says | Status |
| --- | --- | --- |
| [Optional values](language/optional-values.md) | `T?` admits null; steps, operators and functions carry null, and the type always says where null can appear. | partial |
| [Resolving optional values](language/resolving-optional-values.md) | `x ?? fallback` supplies a value for null, `x!` asserts a value is present, and `has_value(x)` tests for one. | partial |
| [Error propagation](language/error-propagation.md) | An annotation error is found before the query runs; an execution error is raised only if the query's result needs the failed value. | implemented |

### Reference

| Page | What it says | Status |
| --- | --- | --- |
| [Syntax summary](language/syntax-summary.md) | One row per construct, with its form and the page that specifies it. | partial |
| [Nesting versus joins](language/nesting-versus-joins.md) | Lifetime spend and shipping cost per customer in NQL, in SQL (wrong and right) and in Malloy: nested lists avoid the fan-out of a join. | implemented |

### Planned

| Page | What it says | Status |
| --- | --- | --- |
| [Casts](language/casts.md) | `x::T` converts a value to type `T`, as a whole; `x::?T` gives null where the value does not convert. | partial |
| [Ordering](language/ordering.md) | `ordered_table`: which operations introduce, preserve or drop a defined row order. | planned |
| [Sort](language/sort.md) | `sort(x, by: key)` orders the elements of a list by a key; `desc` and `collate` wrap a key to change how it compares. | planned |
| [Slices and indexing](language/slices.md) | `xs[n]` selects one element by index, and `xs[:n]`, `xs[n:]`, `xs[n:m]` a range. | planned |
| [Prefix](language/prefix.md) | `prefix(x, of: v, into: {…})` gives each row of an ordered list fields computed from the rows up to it, such as a running total. | planned |
| [Union](language/union.md) | `T union S` combines two tables of the same schema, without duplicates; `union all` keeps them. | planned |
| [Recurse](language/recurse.md) | `recurse(start, step)` repeatedly applies a step to the rows it has reached, to walk a tree or a graph. | planned |

## Implementation

### The plan

| Page | What it says |
| --- | --- |
| [Implementation invariants](implementation/invariants.md) | The invariants of the plan, the builder and the executor, one line each. |
| [LQP](implementation/lqp.md) | The logical query plan is a single-tier DAG: every computation is a node that produces one value, and an edge is a slot of its consumer. |
| [How names become edges](implementation/name-lowering.md) | A name lowers to the node it resolved to: a direct edge for a sibling field, and a `FieldAccessNode` for a field of an input. |
| [Scope](implementation/scope.md) | The frames, the scope and the context paired with each frame: what the LQP builder resolves a name against. |

### Types and rows

| Page | What it says |
| --- | --- |
| [Cardinality](implementation/cardinality.md) | List types nest as struct types do; a type's cardinality is the axes of its outer list levels, and a field's type excludes its struct's list levels. |
| [Alignments](implementation/alignments.md) | An alignment marks where one list level of a value comes from: a catalog entry, or the operator that minted it. |
| [Lifts](implementation/lifts.md) | A value is paired by position with the leading axes of its context and broadcast over the rest, always through an explicit `LiftNode`. |
| [Operator cardinality](implementation/operator-cardinality.md) | The cardinality of each operator's result, given its inputs'. |
| [Worked examples](implementation/worked-examples.md) | Seven queries traced through their types, cardinalities and lifts. |

### Execution

| Page | What it says |
| --- | --- |
| [Execution](implementation/execution.md) | The executor walks the LQP without a scope: values are row-major, the depth of the rows comes from the type's cardinality, and an error is a value. |

### Why it is this way

| Page | What it says |
| --- | --- |
| [NQL is not SQL](implementation/nql-is-not-sql.md) | NQL's values nest, so the conventions of SQL planners do not decide the shape of its plan. |
| [Single-tier or two-tier](implementation/single-tier-or-two-tier.md) | The two plan shapes that were considered, side by side: where a scalar expression such as `b + 2` lives. |
| [Rewrites compared](implementation/rewrites-compared.md) | Column pruning, CSE, predicate pushdown, projection elimination, equality saturation and execution under the single-tier and the two-tier design. |
| [Alternatives to cardinality](implementation/cardinality-alternatives.md) | Designs considered instead of nested list types with a cardinality read from every type: a separate `TableType`, a `ColumnType<T, A>` wrapper, an element at a stored cardinality and a column-major runtime. |

## Directions

| Date | Page | What it says |
| --- | --- | --- |
| 2026-11-10 | [Language evolution](directions/2026-11-10-language-evolution.md) | Designs still to land: integer indexing, pointwise operations between two lists and ordering via value wrappers (agreed), and window functions (not yet agreed); and what is punted. |
| 2026-11-23 | [Alignment identity](directions/2026-11-23-alignment-identity.md) | Make equal cardinalities mean the same rows in the same order, so that rewrites and pointwise operations between lists can rely on alignments. |
| 2026-11-28 | [Semi-structured data](directions/2026-11-28-semi-structured.md) | Query data without a declared schema, such as JSON: steps navigate a `dynamic` value, `->` flattens the lists it meets when the query runs, and casts give typed values. |
| 2026-12-05 | [Type catalog and casts](directions/2026-12-05-type-catalog-and-casts.md) | Conversions from `text`, and from `float` and `timestamp` to `text`; a list literal's common element type and a typed empty list; a list's order as a property of `list`; what the semi-structured work adds to casts. |

## Checking the collection

With the [mdbase CLI](https://mdbase.dev), `mdbase validate` in this
folder checks every page's frontmatter against its type and that the
pages a direction `updates` exist.

From `python/`, `uv run python tools/check_docs.py` also checks the links
between pages, that this file lists every page as its frontmatter
describes it, and that every doc path cited elsewhere in the repo exists.
CI runs both.
