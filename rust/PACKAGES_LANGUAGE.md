# Packages spike: the core and the language, in detail

What the core needs for packages, and the language work that makes `nq` useful.
It continues [PACKAGES_PLAN.md](PACKAGES_PLAN.md); the package API itself is
`crates/nql/src/package/`.

## 1. Reading data

- `SchemaCatalog` maps a name to a `Source`. A constant (the test catalogs) is a
  `Source::value`.
- `NodeKind::Scan { key, request }` and `NodeKind::Link { producer, link: Arc<LinkDef>, request }`
  are the two nodes that read. An empty `request` prints as nothing, so plans of the
  corpus do not change; otherwise the plan text and `explain` show
  `reader.describe(&request)`.
- **Names.** `visit_field_access` and the scope's input-frame lookup find a stored
  field first, then a link (`StructType::link`). A link read is one node per
  (producer, link), beside `field_accesses`. Its type is `effective_field_type` of the
  link's type with **fresh alignments** for its first lists (`with_fresh_first_lists`,
  minted as rows).
- **Executing a link.** Walk the producer's value to its structs. A null struct gives
  null; an error struct, or an error in a key field, gives that error; a null in a key
  field gives null for a to-one link, `[]` for a list. The keys of the others,
  each distinct key once, go to one `read`. Where the link is relational (`to` not empty)
  and `reader.accept(request with by: to)` is not `Exactly`, the executor reads the
  reader whole once per run and pairs rows by a hash of the key fields, converted to
  the `on` fields' common type. The rows of a key: a list; or for a to-one link the first
  row, none: null, and where the type is not optional the error value
  `no 'customer' for customer_id = 7`.
- A `PackageError` ends the query with an `ExecutionError`; it is not an error value.
- **Output, `*`, `group`'s default key** use stored fields, which is what `fields` holds.
  `group`'s `value` rows keep the record's name and links; a link whose key field was
  dropped is not found (`StructType::link` checks). `is_element_field` accepts a link
  read too, so `by: {customer}` works.
- `common_type` keeps `links` where every side has the same `Arc`, else none.

## 2. Functions on domains

A function has its declared signatures (the standard types', which the Python reference
declares) and optionally a **derived** signature: a Rust function from the argument types to a
`Signature`. `choose_signature` tries the declared ones when every argument is a standard
type of the reference (`int`, `float`, `text`, `bool`, `timestamp`), and the derived one
otherwise, or when no declared one fits.

| Function | Derived for | Result |
| --- | --- | --- |
| `+ - *` | numbers | the common type of the arguments' `widest()`; computed exactly for integers and decimals, outside the domain an error value `integer overflow` or `out of range for postgres.numeric` |
| `/` | numbers | two integers: `float`, as today; else the common type, as for `+` (a decimal with a float has none), a decimal quotient rounded to 28 digits |
| `// %` | numbers | as `+` |
| `= !=` | two of one family, or one type | `bool`; exact numbers compare by value without a conversion |
| `< <= > >=` | numbers, text (by code point; a one-of type by declaration), dates and timestamps, `bool` no | `bool` |
| `sum` | a list of numbers | the element's `widest()` |
| `min max` | a list of anything ordered | the element's type, optional |
| `avg` | a list of numbers | `float?`; of decimals the decimal's `widest()?` |

Common type: of the types and the types they widen to, those that all the types convert to
implicitly; of these the narrowest, then, among equal domains, a standard type, then the
first by qualified name. No common type is an
annotation error that names both: `operator '+' takes no text and int`; where a cast would
do, `postgres.int8 and rust.u64 have no common type; cast one of them`.

**Constants.** An argument that is a constant (a literal, `-` of a constant, `+ - *` of
constants, seen through its lift) and does not already have the other side's type is
rebuilt at the other argument's type when that type `holds` the literal's value; text
literals also at a date, timestamp, one-of or opaque type, whose text form they must be: an
annotation error if not (`"shiped" is not a value of postgres.order_status`). The same for the
fallback of `??`. This applies only where another argument is not of the reference's
types, or no declared signature fits.

**Conversions.** `TypeCatalog::conversion(source, target)`: a declared one, else one derived
from `domain::relation`; `implicit_conversion` likewise from `is_implicit`, and every integer to
every float. Never implicit to `dynamic`, except the fallback of `??`. An explicit cast works
wherever `relation` is not `Never`. The standard catalog gains `bytes`, `decimal`, `date`,
`dynamic`; the text forms of `docs/language/casts.md` are kept.

## 3. `dynamic`

As the direction page and prototype settle it (`semi-structured-design`,
`semi-structured-prototype`), on the current core:

- `d.f : dynamic?`; through arrays; null on anything but an object. A step on one dynamic
  value runs per element of an array, or once, and gives one dynamic value
  (`DynamicElements`, `DynamicCollect` nodes).
- A bare name that no frame has, the catalog and the type names included, is a field of the
  innermost dynamic element.
- Operators, aggregates and functions do not take `dynamic`: the error says to cast.
- `d::T` converts from the natural type by `domain::convert`; to `list(T)` and
  `struct(name: T)` the whole value, extra fields ignored, a missing one null. The target of a
  cast from `dynamic` adds list levels, with fresh alignments.
- A cast that drops a `?` is allowed and fails on null (`casts.md`), so `level::text` is
  `text`, and `it[level::text = "error"]` filters.
- Every type converts to `dynamic` explicitly, and for `??` implicitly.
- `struct(name: T, …)` as a type (branch `struct-type-function`), so targets can be structs.
- `entries(d)`: `list(struct(key: text, value: dynamic?))?`. `kind(d)`: `"object"`, `"list"`,
  `"text"`, `"int"`, `"float"`, `"bool"`, or for others their type's name.

## 4. The language a query tool needs

Specified in `docs/language/` and planned there: `sort(x, by: {…})` with `desc`/`asc`
(`sort-rebuild-plan` branch: a direction belongs to a list), indexing `xs[0]`, `xs[-1]` and slices
`xs[a:b]` (`slices.md`; an index out of range is null, so its type is optional),
`recurse(start, step)` (`recurse.md`; `distinct:` by the stored fields; the first form only).

New functions, all scalar, null in null out, over text unless said:
`lower upper trim length contains starts_with ends_with replace split(text, sep) join(list, sep)
slice(text, from, to) matches(text, regex) concat via +? no: concat(a, b, …)`,
`abs round(x, digits) floor ceil`, `date(ts) year month day hour minute weekday truncate(ts, "month")
now()? no: a query reads nothing but its sources`, `add_seconds`, `epoch(ts)`, `if(c, a, b)`? No:
a conditional is a language decision; leave it out and record it.

## 5. The session and pushing down

`Session` (module `session`): packages, catalogs, sources, named queries; `prepare`, `run`,
`write_to`, `explain`, `schema`. After the build, `optimize::push_down(plan)` walks every reading node
that has one consumer chain and offers its reader, in turn: the fields used; each conjunct
of a filter directly on it; a sort; a slice; an aggregate that is the only consumer. What is
accepted `Exactly` leaves the plan; `AtLeast` stays in it. Two consumers: the fields only.

`stream`: a plan is run batch by batch where its root's first axis comes from the scan of one
source through nodes that act per row of it (field reads, functions, structs, casts, filters, lifts
from outside, links, anything on deeper axes), and through a final aggregate that declares `merge`
(`count sum min max any all`, `avg` by sum and count) or a `group` of mergeable aggregates.
