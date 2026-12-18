# Rebuilding the prototype on main

This branch predates many changes on `main`. It is to be rebuilt on
`main` once explicit casts land there (type catalog session), rather than
rebased commit by commit. The design is
`docs/directions/2026-11-28-semi-structured.md` (#138).

## What changed on main since this branch

- **Tests (#141, #152).** Queries live in families in `tests/queries.py`
  on catalogs in `tests/catalogs.py`; a family's snapshot test is
  `tests/planner/snapshot/test_<family>.py`, and a new family needs a web
  playground snapshot entry. Reuse `build_casts_catalog` where it fits.
- **Paths (#142).** The AST is right-deep, `Dot(source, body)`, and
  `x.f[p]` is `x.(f[p])`. Typed paths now nest the way this branch's
  distributed step (`_distributed_step`) fakes for dynamic paths, so that
  rewrite should mostly go: dynamic steps follow main's rule.
- **Scope (#145, #148, #149, #150).** `Scope` pairs frames with contexts
  (`scope.enter`, `scope.push`, `Context.input`); `StructFrame` is
  `OutputFrame`; a struct literal binds nothing, so `nq` no longer needs
  the name `doc`; `*` expands the bound value; `InputFrame.lookup`
  returns an `InputField` and the builder makes one field read per
  producer and field. The dynamic fallback should return an
  `InputField`-like record the same way, replacing this branch's cache
  and its fallback-read identity check.
- **Types (#170, #175).** `NqlType(kind, optional)` with nested
  `ListType`; `dynamic` becomes one more primitive of the type catalog
  and a type name. Type names must resolve before the dynamic fallback,
  or `events.(age!::int)` reads `int` as a field.
- **Casts (#151, #157, explicit casts to come).** A cast names the whole
  value's type, spelled `list(T)`; dropping `?` needs `!`, so a strict
  cast of a dynamic field read is `x!::T`; `int -> float` is implicit.
  Main's `CastNode(operand, conversion, cast_if)` converts each element
  with one primitive conversion and keeps the operand's axes. A dynamic
  value cast to `list(T)` adds a list level and one cast to `struct{…}`
  builds a struct: extend `CastNode` or add a node for casts from
  `dynamic` (an implementation choice to put to the owner).
- **Optional values (#134, #135, #136, #144, #185): done on main.** A
  projection on a value that may be null gives null where it is null,
  and over a list's optional elements skips the missing ones, so `it`
  inside a step over a dynamic array is `dynamic`, not `dynamic?`;
  filters see every element. `??`, `has_value` and `!` act on a list's
  optional elements. Every type converts to `dynamic` implicitly (owner's
  decision), so `events.amount ?? 0` works on `list(dynamic?)`. #144
  makes errors values: `??` drops the fallback's error where the value
  is present.

## Then

- Rewrite `nq/README.md` for the rules above (every strict cast of a
  field read gains `!`; whole-value casts; no `doc`) and keep it executed
  by its test.
- Update the "Prototype" section of the direction doc.
