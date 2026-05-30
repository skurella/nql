# Typing Rules

**NOTE**: vibecoded typing rules. Use only as inspiration. Real draft in [typing.md](./typing.md).



Draft. User-facing typing rules for NQL. Inference rules in
natural-deduction (Gentzen) style: premises above the bar, conclusion
below, optional rule name on the right.

$$
\dfrac{\text{premises}}{\text{conclusion}}\;\textsf{Name}
$$

The typing judgment is $\Gamma \vdash e : \tau$ — under scope $\Gamma$,
expression $e$ has type $\tau$. See [query-language.md](query-language.md)
for the surface syntax these rules cover, and
[scope.md](scope.md) for the scope model. The contributor-facing
cardinality stack notation lives in [cardinality.md](cardinality.md);
this document does not use it.

## Type grammar

$$
\begin{array}{lcll}
\sigma &::=& \mathtt{int} \mid \mathtt{text} \mid \mathtt{float} \mid \mathtt{bool} \mid \mathtt{timestamp} & \text{scalar bases}\\[2pt]
\tau &::=& \sigma & \text{scalar}\\
     &\mid& \mathtt{struct}(\overline{\phi}) & \text{record}\\
     &\mid& \mathtt{table}(\overline{\phi}) & \text{unordered multiset of rows}\\
     &\mid& \mathtt{ordered\_table}(\overline{\phi}) & \text{table with stable row order}\\
     &\mid& \tau? & \text{nullable}\\[2pt]
\phi &::=& \ell : \tau & \text{field}
\end{array}
$$

Subtyping: $\mathtt{ordered\_table}(\overline{\phi}) <: \mathtt{table}(\overline{\phi})$.
The rule $\tau <: \tau?$ is **not** built in — promotion from $\tau$ to
$\tau?$ must be made explicit by resolvers (`.or`, `!`, `.has_value()`).

Distinct field names are required in every $\overline{\phi}$.

In what follows, $\overline{\phi}$ is a list $\ell_1 : \tau_1, \ldots,
\ell_n : \tau_n$ and $\mathtt{T}(\overline{\phi})$ stands for either
$\mathtt{table}(\overline{\phi})$ or $\mathtt{ordered\_table}(\overline{\phi})$.

## Scope

A **scope** $\Gamma$ is a stack of frames; lookup walks innermost
outward. The top-level scope $\Gamma_0$ holds the catalog. Inside a
projection or filter body, the input's fields are pushed as one frame;
inside a struct or projection body, completed sibling items form a
second frame above it. Names do **not** walk through projection
boundaries (see [scope.md](scope.md)).

## Literals

$$
\dfrac{n \in \mathbb{Z}}{\Gamma \vdash n : \mathtt{int}}\;\textsf{T-IntLit}
\qquad
\dfrac{s \in \mathtt{string}}{\Gamma \vdash s : \mathtt{text}}\;\textsf{T-TextLit}
$$

$$
\dfrac{b \in \lbrace \mathtt{true}, \mathtt{false} \rbrace}{\Gamma \vdash b : \mathtt{bool}}\;\textsf{T-BoolLit}
\qquad
\dfrac{f \in \mathbb{R}}{\Gamma \vdash f : \mathtt{float}}\;\textsf{T-FloatLit}
$$

## Name reference

A bare identifier resolves through the scope stack to a field of the
current row (inside a projection / filter body) or to a sibling defined
earlier in the same body.

$$
\dfrac{\Gamma(\ell) = \tau}{\Gamma \vdash \ell : \tau}\;\textsf{T-Name}
$$

## Field access

Struct field access reads the field's stored type. The same rule also
covers reading a field of the *current row* via dot-prefix (`.f`) — that
is just an explicit reference to the input frame's field $\ell$.

$$
\dfrac{\Gamma \vdash e : \mathtt{struct}(\overline{\phi}) \qquad \ell_j : \tau_j \in \overline{\phi}}
      {\Gamma \vdash e.\ell_j : \tau_j}\;\textsf{T-FieldAccess}
$$

Null propagates through `.`:

$$
\dfrac{\Gamma \vdash e : \mathtt{struct}(\overline{\phi})?\qquad \ell_j : \tau_j \in \overline{\phi}}
      {\Gamma \vdash e.\ell_j : \tau_j?}\;\textsf{T-FieldAccess-Null}
$$

## Arithmetic, comparison, logical

Binary and unary operators are scalar-only. Their result is nullable if
*any* operand is nullable.

$$
\dfrac{
  \Gamma \vdash e_1 : \sigma_1 \quad
  \Gamma \vdash e_2 : \sigma_2 \quad
  \mathrm{op} : \sigma_1 \times \sigma_2 \to \sigma
}{
  \Gamma \vdash e_1 \mathbin{\mathrm{op}} e_2 : \sigma
}\;\textsf{T-BinOp}
$$

$$
\dfrac{
  \Gamma \vdash e_1 : \sigma_1^? \quad
  \Gamma \vdash e_2 : \sigma_2^? \quad
  \mathrm{op} : \sigma_1 \times \sigma_2 \to \sigma \quad
  \text{at least one of }\sigma_i^?\text{ is nullable}
}{
  \Gamma \vdash e_1 \mathbin{\mathrm{op}} e_2 : \sigma?
}\;\textsf{T-BinOp-Null}
$$

(where $\sigma_i^?$ stands for $\sigma_i$ or $\sigma_i?$.)

$$
\dfrac{\Gamma \vdash e : \sigma \qquad \mathrm{op} : \sigma \to \sigma'}
      {\Gamma \vdash \mathrm{op}\;e : \sigma'}\;\textsf{T-UnaryOp}
$$

## Nullability resolvers

$$
\dfrac{\Gamma \vdash e : \tau? \qquad \Gamma \vdash d : \tau}
      {\Gamma \vdash e.\mathtt{or}(d) : \tau}\;\textsf{T-Or}
\qquad
\dfrac{\Gamma \vdash e : \tau?}
      {\Gamma \vdash e\,! : \tau}\;\textsf{T-Assert}
$$

$$
\dfrac{\Gamma \vdash e : \tau?}
      {\Gamma \vdash e.\mathtt{has\_value}() : \mathtt{bool}}\;\textsf{T-HasValue}
$$

## Cast

The target type's nullability must match the source's.

$$
\dfrac{\Gamma \vdash e : \sigma \qquad \mathrm{cast} : \sigma \to \sigma'}
      {\Gamma \vdash e :: \sigma' : \sigma'}\;\textsf{T-Cast}
\qquad
\dfrac{\Gamma \vdash e : \sigma? \qquad \mathrm{cast} : \sigma \to \sigma'}
      {\Gamma \vdash e :: \sigma'? : \sigma'?}\;\textsf{T-Cast-Null}
$$

Mixing source and target nullability is rejected (`maybe::date` is a
compile error; use `maybe!::date` or `maybe::date?`).

## Scan

The root frame holds the catalog. A bare identifier $T$ at top level
denotes a scan, yielding a `table` of the catalog's row schema.

$$
\dfrac{\mathrm{Catalog}(T) = \overline{\phi}}
      {\Gamma_0 \vdash T : \mathtt{table}(\overline{\phi})}\;\textsf{T-Scan}
$$

## Struct literal

Each item is checked under the scope extended with the items that
preceded it (so item $i$ sees items $1\ldots i{-}1$). Field names must
be distinct.

$$
\dfrac{
  \begin{array}{c}
    \forall i.\;\; \Gamma,\; \ell_1 : \tau_1, \ldots, \ell_{i-1} : \tau_{i-1} \vdash e_i : \tau_i \\
    \ell_1, \ldots, \ell_n \text{ distinct}
  \end{array}
}{
  \Gamma \vdash \lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{struct}(\overline{\ell_i : \tau_i})
}\;\textsf{T-Struct}
$$

## Projection

`{}` applies to a struct, table, or ordered_table. The body is checked
under the scope extended with the input's fields. Output shape mirrors
the input's:

$$
\dfrac{
  \begin{array}{c}
    \Gamma \vdash e : \mathtt{T}(\overline{\phi}) \\
    \Gamma,\; \overline{\phi} \vdash \lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{struct}(\overline{\ell_i : \tau_i})
  \end{array}
}{
  \Gamma \vdash e\,\lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{T}(\overline{\ell_i : \tau_i})
}\;\textsf{T-Projection}
$$

where $\mathtt{T} \in \lbrace \mathtt{struct}, \mathtt{table}, \mathtt{ordered\_table} \rbrace$
— the constructor is preserved. Sugar:

- bare field $\ell$ desugars to $\ell : \ell$;
- `*` desugars to bare fields not already emitted.

## Filter

A filter applies to a `table` / `ordered_table`. The predicate is
checked under the input's fields and must be **non-nullable** `bool` —
nulls must be resolved first.

$$
\dfrac{
  \Gamma \vdash e : \mathtt{T}(\overline{\phi}) \qquad
  \Gamma,\; \overline{\phi} \vdash p : \mathtt{bool}
}{
  \Gamma \vdash e[p] : \mathtt{T}(\overline{\phi})
}\;\textsf{T-Filter}
$$

## Slice

`[n]` returns a single row as a struct (non-deterministic on unordered
tables). `[n:m]` and `[:n]` / `[n:]` preserve the constructor.

$$
\dfrac{\Gamma \vdash e : \mathtt{T}(\overline{\phi}) \qquad n \in \mathbb{Z}}
      {\Gamma \vdash e[n] : \mathtt{struct}(\overline{\phi})}\;\textsf{T-Slice-One}
\qquad
\dfrac{\Gamma \vdash e : \mathtt{T}(\overline{\phi})}
      {\Gamma \vdash e[n:m] : \mathtt{T}(\overline{\phi})}\;\textsf{T-Slice-Range}
$$

## Order-by

$$
\dfrac{\Gamma \vdash e : \mathtt{T}(\overline{\phi}) \qquad
       \forall i.\;\; \Gamma,\; \overline{\phi} \vdash k_i : \sigma_i}
      {\Gamma \vdash e.\mathtt{order\_by}(\overline{k_i}) : \mathtt{ordered\_table}(\overline{\phi})}\;\textsf{T-OrderBy}
$$

## Group-by

Keys are resolved *structurally* against the input's field list, not by
walking the surrounding scope. The result is a `table` whose rows have
the key fields plus a nested `value` field containing the non-key fields.

$$
\dfrac{
  \begin{array}{c}
    \Gamma \vdash e : \mathtt{T}(\overline{\ell_j : \tau_j}) \\
    \lbrace \overline{k_m} \rbrace \subseteq \lbrace \overline{\ell_j} \rbrace \qquad
    \overline{v_n} = \overline{\ell_j} \setminus \overline{k_m}
  \end{array}
}{
  \Gamma \vdash e.\mathtt{group\_by}(\overline{k_m}) :
    \mathtt{table}(\overline{k_m : \tau_{k_m}},\; \mathtt{value} : \mathtt{table}(\overline{v_n : \tau_{v_n}}))
}\;\textsf{T-GroupBy}
$$

## Flatten

`.flatten(f)` unnests a nested-table field. Each inner row inherits the
outer row's remaining fields (lateral-join semantics). Result is always
`table`.

$$
\dfrac{
  \Gamma \vdash e : \mathtt{T}(\overline{\ell_j : \tau_j},\; f : \mathtt{table}(\overline{\psi}))
}{
  \Gamma \vdash e.\mathtt{flatten}(f) : \mathtt{table}(\overline{\ell_j : \tau_j},\; \overline{\psi})
}\;\textsf{T-Flatten}
$$

## Distinct

$$
\dfrac{\Gamma \vdash e : \mathtt{T}(\overline{\ell_j : \tau_j}) \qquad
       \lbrace \overline{k_m} \rbrace \subseteq \lbrace \overline{\ell_j} \rbrace}
      {\Gamma \vdash e.\mathtt{distinct}(\overline{k_m}) : \mathtt{table}(\overline{k_m : \tau_{k_m}})}\;\textsf{T-Distinct}
$$

## Union

Both sides must agree on their field list. Ordering is lost.

$$
\dfrac{\Gamma \vdash e_1 : \mathtt{T_1}(\overline{\phi}) \qquad
       \Gamma \vdash e_2 : \mathtt{T_2}(\overline{\phi})}
      {\Gamma \vdash e_1\;\mathtt{union}\;e_2 : \mathtt{table}(\overline{\phi})}\;\textsf{T-Union}
$$

## Aggregate

Aggregates collapse a table to a scalar. `count` always returns
`int`; every other aggregate returns $\sigma?$ (null on an empty input).

$$
\dfrac{\Gamma \vdash e : \mathtt{T}(\overline{\phi})}
      {\Gamma \vdash e.\mathtt{count}() : \mathtt{int}}\;\textsf{T-Count}
$$

$$
\dfrac{
  \Gamma \vdash e : \mathtt{T}(\overline{\phi}) \qquad
  \Gamma,\; \overline{\phi} \vdash x : \sigma \qquad
  \mathrm{agg} \in \lbrace \mathtt{sum}, \mathtt{min}, \mathtt{max}, \mathtt{avg} \rbrace
}{
  \Gamma \vdash e.\mathrm{agg}(x) : \sigma?
}\;\textsf{T-Aggregate}
$$

## Relationship traversal

Inside a projection body, `.rel{...}` follows a schema-defined
relationship from the current row. To-many produces `table`; to-one
produces `struct?`.

$$
\dfrac{
  \begin{array}{c}
    \Gamma = \Gamma',\; \overline{\phi_{\text{src}}} \\
    \mathrm{Rel}(\text{src} \to \text{many}\;\text{tgt}) \qquad
    \mathrm{Catalog}(\text{tgt}) = \overline{\phi_{\text{tgt}}} \\
    \Gamma,\; \overline{\phi_{\text{tgt}}} \vdash \lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{struct}(\overline{\ell_i : \tau_i})
  \end{array}
}{
  \Gamma \vdash .\mathrm{rel}\,\lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{table}(\overline{\ell_i : \tau_i})
}\;\textsf{T-Rel-Many}
$$

$$
\dfrac{
  \begin{array}{c}
    \Gamma = \Gamma',\; \overline{\phi_{\text{src}}} \\
    \mathrm{Rel}(\text{src} \to \text{one}\;\text{tgt}) \qquad
    \mathrm{Catalog}(\text{tgt}) = \overline{\phi_{\text{tgt}}} \\
    \Gamma,\; \overline{\phi_{\text{tgt}}} \vdash \lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{struct}(\overline{\ell_i : \tau_i})
  \end{array}
}{
  \Gamma \vdash .\mathrm{rel}\,\lbrace \overline{\ell_i : e_i} \rbrace : \mathtt{struct}(\overline{\ell_i : \tau_i})?
}\;\textsf{T-Rel-One}
$$

Omitting the projection block is equivalent to `{*}`.

---

## Pointwise semantics — where did they go?

These user-facing rules say nothing about row-by-row correspondence:
when you write `price * 0.9` inside `product{discounted: price * 0.9}`,
the rule simply checks `price : float`, `0.9 : float`, and yields
`discounted : float`. That `price` is read once per row — and that
two columns combined with `+` must come from the same row alignment —
is enforced internally via *cardinality stacks*, described in
[cardinality.md](cardinality.md).

For most surface-level reasoning, this is invisible: you can write
`a.b.c` and `t1.x + t2.y` and the system either accepts it or rejects
it with a clear error. The cardinality machinery exists so that
silently-divergent row sets are *rejected at compile time* rather than
producing accidental cross-products. If you ever see a "cardinality
incompatible" error, that's the contributor-facing layer reaching the
surface.

### Soundness gap

The user-facing rules above are an **over-approximation** of what the
system actually accepts: a query can pass these rules and still fail
cardinality checking. The one-way claim that does hold is

> **Soundness of cardinality w.r.t. user-facing rules.** If
> cardinality.md accepts a query, then the rules above accept it too.

The converse does not. Concretely, consider this schema:

```
create table customer(name text);
create table order(total float);
create table review(score float);

create relationship from customer to many order;
create relationship from customer to many review;
```

and this query:

```
customer{
    orders: .order,
    reviews: .review,
    diff: orders.total - reviews.score
}
```

By the rules above:

- `orders : table(total: float)`, `reviews : table(score: int)` by `T-Rel-Many`.
- `orders.total` is field access on a sibling, yielding `float`.
- `reviews.score` likewise yields `float`.
- `float - float : float` by `T-BinOp`.
- The whole `diff` field type-checks; the surrounding projection produces
  `table(orders: table(total: float), reviews: table(score: float), diff: float)`.

The query is nevertheless **rejected** at the cardinality level.
`orders.total` lives at cardinality `(Customer, Order)`; `reviews.score`
lives at `(Customer, Review)`. They share the prefix `(Customer,)` but
diverge after it (`Order` vs `Review`), so `T-BinOp`'s "prefix-related
operands" precondition — the one the user-facing rule doesn't mention —
fails. There is no row-by-row correspondence between an order and a
review of the same customer; pretending there is would be a silent
cross-product. The contributor-facing rule rejects it.

This is the same shape as the load-bearing case in
[cardinality.md](cardinality.md): two values with a shared outer prefix
but divergent inner tails cannot be combined pointwise without an
explicit operator (a join-like construct, which NQL does not currently
expose at the surface).

A future user-facing surface for this discipline is the `as`-label
mechanism sketched in [query-language.md](query-language.md): once
every table-shaped binding carries an explicit frame label and binary
operators require *prefix-related label chains*, the soundness claim
can be promoted to an equivalence, and "cardinality incompatible"
errors will be statable in user vocabulary as "these operands come
from unrelated frames".

## Out of scope (today)

- `prefix` / `suffix`, `recurse` — pending in the implementation.
- Frame labels (`as`) and qualified lookup (`combined.all_time_best`).
- Richer `*` semantics beyond skip-already-seen.
- Named relationships and reverse traversal — straightforward
  extensions of `T-Rel-Many` / `T-Rel-One` with the relationship lookup
  parameterized by a name and direction.
