"""Shared substrate for the optimizer prototypes (spike, not for merging).

Three things every prototype engine needs:

- A generic view of LQP nodes: `kind`, `params` (the non-node attributes)
  and `children` (the node-valued slots), so engines can match and rebuild
  nodes without a case per node kind.
- Type inference: every node's `output_type` is a function of its kind,
  params and children's types, plus the alignments that a filter or group
  mints. `Interner` re-derives types on construction, so a rewrite never
  states a type and an alignment change below a node propagates to every
  node above it on rebuild.
- Hash-consing with structurally minted alignments. A filter or group
  mints a fresh alignment; here the minted alignment is a function of the
  node's structural key (its kind and its children), so two structurally
  equal filters mint the same alignment and can be one node. Minted
  alignments behave like binders: interning is equality up to renaming
  them (alpha-equivalence), and this makes it plain equality.

Plus `OuterFilterNode`, an optimizer-only node: filter one outer axis of a
deeper value by a predicate at a prefix of its cardinality. A `FilterNode`
is the case where the predicate is at the input's whole cardinality.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator
from dataclasses import dataclass
from typing import Any

from nql.exec.executor import Executor
from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.exec.values import Value
from nql.planner import lqp
from nql.types import (
    Alignment,
    BoolType,
    Cardinality,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    relative_field_type,
    struct_element,
)

# --- The optimizer-only node --------------------------------------------------


@dataclass(eq=False)
class OuterFilterNode(lqp.AbstractLQPNode):
    """Keeps the elements of axis `len(predicate cardinality) - 1` of
    `input` whose predicate is true. The predicate is at a prefix of the
    input's cardinality; the output replaces that axis's alignment with
    `alignment` and keeps the input's deeper axes. With the predicate at the
    input's whole cardinality this is a `FilterNode`."""

    input: Any
    predicate: Any

    def __post_init__(self) -> None:
        input_cardinality = self.input.output_type.cardinality
        predicate_cardinality = self.predicate.output_type.cardinality
        k = len(predicate_cardinality)
        assert 0 < k < len(input_cardinality), (
            f"OuterFilterNode predicate {predicate_cardinality} is not a strict "
            f"prefix of input {input_cardinality}"
        )
        assert input_cardinality[:k] == predicate_cardinality
        output_cardinality = self.output_type.cardinality
        assert len(output_cardinality) == len(input_cardinality)
        assert output_cardinality[: k - 1] == input_cardinality[: k - 1]
        assert output_cardinality[k:] == input_cardinality[k:]
        assert output_cardinality[k - 1] is not input_cardinality[k - 1]


@dataclass(eq=False)
class LookupNode(lqp.AbstractLQPNode):
    """For each element of `probe` (one value per outer row, at cardinality
    D), the elements of `input` (at (B, ...)) whose `key` (at (B,)) equals
    it, in input order. Equals `Filter(Lift(input, d, 0), key = probe)`, the
    shape of a correlated equality filter `inner[k = outer_k]`, but indexes
    `key` once instead of comparing every pair. `predicate` is that equality;
    it is not evaluated, it decides the minted alignment, which is the one
    the filter it replaces mints."""

    input: Any
    key: Any
    probe: Any
    predicate: Any

    def __post_init__(self) -> None:
        input_cardinality = self.input.output_type.cardinality
        probe_cardinality = self.probe.output_type.cardinality
        assert self.key.output_type.cardinality == input_cardinality[:1]
        output_cardinality = self.output_type.cardinality
        assert output_cardinality[: len(probe_cardinality)] == probe_cardinality
        assert output_cardinality[len(probe_cardinality) + 1 :] == input_cardinality[1:]


def _lookup(input_value: Value, key: Value, probe: Value, depth: int) -> Value:
    assert isinstance(input_value, list) and isinstance(key, list)
    index: dict[Any, list[int]] = {}
    for i, k in enumerate(key):
        index.setdefault(k, []).append(i)

    def go(p: Value, d: int) -> Value:
        if d > 0:
            assert isinstance(p, list)
            return [go(x, d - 1) for x in p]
        return [input_value[i] for i in index.get(p, [])]

    return go(probe, depth)


def _outer_filter(value: Value, predicate: Value, depth: int) -> Value:
    assert isinstance(value, list) and isinstance(predicate, list)
    if depth == 0:
        return [v for v, keep in zip(value, predicate, strict=True) if keep]
    return [_outer_filter(v, p, depth - 1) for v, p in zip(value, predicate, strict=True)]


class OptExecutor(Executor):
    """The executor plus `OuterFilterNode`, counting the values each node
    produces (`work`): every list element and scalar of every node's
    result, each node once."""

    def __init__(self, catalog: Any) -> None:
        super().__init__(catalog)
        self.work = 0
        self._memo: dict[int, tuple[Any, Value]] = {}

    def execute(self, node: Any) -> Value:  # type: ignore[override]
        # Executor.execute is memoized by functools.cache on the method, which
        # keeps every executor and value alive for the process: fine for one
        # query, out of memory for a harness that runs thousands. A memo per
        # executor instead; the node is kept with its value so ids stay unique.
        hit = self._memo.get(id(node))
        if hit is not None:
            return hit[1]
        value = self._eval(node)
        self._memo[id(node)] = (node, value)
        return value

    def _eval(self, node: Any) -> Value:
        if isinstance(node, LookupNode):
            result = _lookup(
                self.execute(node.input),
                self.execute(node.key),
                self.execute(node.probe),
                len(node.probe.output_type.cardinality),
            )
        elif isinstance(node, OuterFilterNode):
            result = _outer_filter(
                self.execute(node.input),
                self.execute(node.predicate),
                len(node.predicate.output_type.cardinality) - 1,
            )
        else:
            result = super()._eval(node)
        if not isinstance(node, lqp.ScanNode):  # a catalog lookup computes nothing
            self.work += _size(result)
        return result


def _size(value: Value) -> int:
    if isinstance(value, list):
        return 1 + sum(_size(v) for v in value)
    if isinstance(value, dict):
        return sum(_size(v) for v in value.values())
    return 1


# --- Generic view -------------------------------------------------------------

type Node = Any  # an lqp node or OuterFilterNode


def kind(node: Node) -> str:
    return type(node).__name__.removesuffix("Node")


def children(node: Node) -> tuple[Node, ...]:
    """The node-valued slots, in a fixed order per kind."""
    match node:
        case lqp.LiteralNode() | lqp.ScanNode():
            return ()
        case lqp.ProjectionNode(fields=fields, input=input_node):
            kids = tuple(child for _, child in fields)
            return kids if input_node is None else (*kids, input_node)
        case lqp.FieldAccessNode(producer=producer):
            return (producer,)
        case lqp.LiftNode(producer=producer, donor=donor):
            return (producer, donor)
        case lqp.FilterNode(input=i, predicate=p) | OuterFilterNode(input=i, predicate=p):
            return (i, p)
        case LookupNode(input=i, key=k, probe=p, predicate=q):
            return (i, k, p, q)
        case lqp.GroupByNode(input=i, key=k):
            return (i, k)
        case lqp.BinaryExprNode(left=left, right=right):
            return (left, right)
        case lqp.UnaryExprNode(operand=operand) | lqp.AggregateNode(operand=operand):
            return (operand,)
        case _:
            raise AssertionError(node)


def params(node: Node) -> tuple[Any, ...]:
    """The non-node attributes that, with the kind and children, determine
    the node (its type included)."""
    match node:
        case lqp.LiteralNode(value=value):
            # repr too: -0.0 == 0.0 but they are different literals.
            return (type(value).__name__, value, repr(value))
        case lqp.ScanNode(key=key):
            return (key,)
        case lqp.ProjectionNode(fields=fields, input=input_node):
            return (tuple(name for name, _ in fields), input_node is not None)
        case lqp.FieldAccessNode(field_name=name):
            return (name,)
        case lqp.LiftNode(zip_depth=zip_depth):
            return (zip_depth,)
        case lqp.BinaryExprNode(op=op) | lqp.UnaryExprNode(op=op):
            return (op.symbol,)
        case lqp.AggregateNode(op=op, output_type=t):
            return (op.name, len(t.cardinality))
        case _:
            return ()


def walk(root: Node) -> Iterator[Node]:
    """Every node reachable from `root`, children before parents, once each."""
    seen: set[int] = set()
    stack: list[tuple[Node, bool]] = [(root, False)]
    while stack:
        node, expanded = stack.pop()
        if expanded:
            yield node
            continue
        if id(node) in seen:
            continue
        seen.add(id(node))
        stack.append((node, True))
        for child in reversed(children(node)):
            if id(child) not in seen:
                stack.append((child, False))


def node_count(root: Node) -> int:
    return sum(1 for _ in walk(root))


def kind_counts(root: Node) -> dict[str, int]:
    counts: dict[str, int] = {}
    for node in walk(root):
        counts[kind(node)] = counts.get(kind(node), 0) + 1
    return counts


# --- Construction with type inference and hash-consing ------------------------


# One NaN object for every NaN literal: nan != nan, but tuple keys compare
# elements by identity first, so a shared NaN makes NaN literals hash-cons.
NAN = float("nan")


def canonical_literal(value: Any) -> Any:
    return NAN if isinstance(value, float) and value != value else value


def literal_element(value: object) -> Any:
    if isinstance(value, bool):
        return BoolType()
    if isinstance(value, int):
        return IntType()
    if isinstance(value, float):
        return FloatType()
    assert isinstance(value, str)
    return TextType()


class Interner:
    """Builds LQP nodes with inferred types. With `share=True` (the default)
    it hash-conses: a node structurally equal to one built before is that
    node, and a filter or group mints the alignment of its structural key.
    With `share=False` every call builds a fresh node and mints fresh
    alignments, like the LQP builder."""

    def __init__(self, share: bool = True) -> None:
        self.share = share
        self._table: dict[tuple[Any, ...], Node] = {}
        self._minted: dict[tuple[Any, ...], tuple[Alignment, ...]] = {}
        self.hits = 0
        # Everything whose id is in a key, kept alive so ids stay unique.
        self._alive: list[Any] = []

    # A node's structural key: kind, params, children by identity.
    def _key(self, kind_name: str, node_params: tuple[Any, ...], kids: tuple[Node, ...]) -> Any:
        return (kind_name, node_params, tuple(id(k) for k in kids))

    def _intern(self, node: Node) -> Node:
        if not self.share:
            return node
        self._alive.append(node)
        key = self._key(kind(node), params(node), children(node))
        existing = self._table.get(key)
        if existing is not None:
            self.hits += 1
            return existing
        self._table[key] = node
        # Keep children alive so their ids stay unique for the table's life.
        return node

    def _mint(
        self, kind_name: str, kids: tuple[Node, ...], n: int, extra: Any = ()
    ) -> tuple[Alignment, ...]:
        if not self.share:
            return tuple(Alignment() for _ in range(n))
        self._alive.append(kids)
        key = (kind_name, tuple(id(k) for k in kids), extra)
        if key not in self._minted:
            self._minted[key] = tuple(Alignment() for _ in range(n))
        return self._minted[key]

    # Smart constructors. Each infers `output_type` from its arguments.

    def literal(self, value: int | float | str | bool) -> Node:
        value = canonical_literal(value)
        return self._intern(lqp.LiteralNode(NqlType(literal_element(value)), value))

    def scan(self, key: str, nql_type: NqlType) -> Node:
        return self._intern(lqp.ScanNode(nql_type, key))

    def field_access(self, producer: Node, name: str) -> Node:
        producer_type = producer.output_type
        field_type = struct_element(producer_type).get_field(name).field_type
        output_type = effective_field_type(field_type, producer_type.cardinality)
        return self._intern(lqp.FieldAccessNode(output_type, producer, name))

    def lift(self, producer: Node, donor: Node, zip_depth: int) -> Node:
        p = producer.output_type
        cardinality = donor.output_type.cardinality + p.cardinality[zip_depth:]
        return self._intern(
            lqp.LiftNode(NqlType(p.element, cardinality), producer, donor, zip_depth)
        )

    def binary(self, symbol: str, left: Node, right: Node) -> Node:
        op = BINARY_OPS[symbol]
        element = op.resolve(left.output_type.element, right.output_type.element)
        assert element is not None
        output_type = NqlType(element, left.output_type.cardinality)
        return self._intern(lqp.BinaryExprNode(output_type, op, left, right))

    def unary(self, symbol: str, operand: Node) -> Node:
        op = UNARY_OPS[symbol]
        element = op.resolve(operand.output_type.element)
        assert element is not None
        output_type = NqlType(element, operand.output_type.cardinality)
        return self._intern(lqp.UnaryExprNode(output_type, op, operand))

    def aggregate(self, name: str, operand: Node, context_depth: int) -> Node:
        op = AGGREGATE_OPS[name]
        element = op.resolve(operand.output_type.element)
        assert element is not None
        output_type = NqlType(element, operand.output_type.cardinality[:context_depth])
        return self._intern(lqp.AggregateNode(output_type, op, operand))

    def projection(self, fields: tuple[tuple[str, Node], ...], input_node: Node | None) -> Node:
        cardinality: Cardinality = () if input_node is None else input_node.output_type.cardinality
        struct = StructType(
            fields=tuple(
                FieldDef(name, relative_field_type(child.output_type, cardinality))
                for name, child in fields
            )
        )
        return self._intern(lqp.ProjectionNode(NqlType(struct, cardinality), fields, input_node))

    def filter(self, input_node: Node, predicate: Node) -> Node:
        t = input_node.output_type
        (minted,) = self._mint("Filter", (predicate,), 1, extra=t.cardinality)
        output_type = NqlType(t.element, (*t.cardinality[:-1], minted))
        return self._intern(lqp.FilterNode(output_type, input_node, predicate))

    def outer_filter(self, input_node: Node, predicate: Node) -> Node:
        """`predicate` filters axis len(predicate cardinality) - 1 of input;
        a plain filter when that is input's last axis."""
        t = input_node.output_type
        k = len(predicate.output_type.cardinality)
        if k == len(t.cardinality):
            return self.filter(input_node, predicate)
        # Mint by (predicate, input's axes up to k), as `filter` does: every
        # value restricted by one predicate at one axis keeps the same rows of
        # that axis, so all of them share the minted alignment.
        (minted,) = self._mint("Filter", (predicate,), 1, extra=t.cardinality[:k])
        cardinality = (*t.cardinality[: k - 1], minted, *t.cardinality[k:])
        return self._intern(OuterFilterNode(NqlType(t.element, cardinality), input_node, predicate))

    def lookup(self, input_node: Node, key: Node, probe: Node, predicate: Node) -> Node:
        t = input_node.output_type
        prefix = (*probe.output_type.cardinality, t.cardinality[0])
        # The alignment the restriction `outer_filter(Lift(input, d, 0),
        # predicate)` would mint, so the lookup and any restriction it
        # replaces agree.
        (minted,) = self._mint("Filter", (predicate,), 1, extra=prefix)
        cardinality = (*probe.output_type.cardinality, minted, *t.cardinality[1:])
        return self._intern(
            LookupNode(NqlType(t.element, cardinality), input_node, key, probe, predicate)
        )

    def group(self, input_node: Node, key: Node) -> Node:
        groups, values = self._mint("Group", (input_node, key), 2)
        input_type = input_node.output_type
        input_struct = struct_element(input_type)
        key_struct = struct_element(key.output_type)
        key_names = {f.name for f in key_struct.fields}
        value_type = NqlType(
            StructType(fields=tuple(f for f in input_struct.fields if f.name not in key_names)),
            (values,),
        )
        output_type = NqlType(
            StructType(fields=(*key_struct.fields, FieldDef("value", value_type))),
            (*input_type.cardinality[:-1], groups),
        )
        return self._intern(lqp.GroupByNode(output_type, input_node, key))

    def rebuild(self, node: Node, kids: tuple[Node, ...]) -> Node:
        """`node` with its children replaced by `kids` (same order as
        `children(node)`), types re-inferred."""
        match node:
            case lqp.LiteralNode(value=value):
                return self.literal(value)
            case lqp.ScanNode(key=key, output_type=t):
                return self.scan(key, t)
            case lqp.ProjectionNode(fields=fields, input=input_node):
                names = [name for name, _ in fields]
                field_kids = kids[: len(names)]
                new_input = kids[len(names)] if input_node is not None else None
                return self.projection(tuple(zip(names, field_kids, strict=True)), new_input)
            case lqp.FieldAccessNode(field_name=name):
                return self.field_access(kids[0], name)
            case lqp.LiftNode(zip_depth=zip_depth):
                return self.lift(kids[0], kids[1], zip_depth)
            case lqp.FilterNode():
                return self.filter(kids[0], kids[1])
            case OuterFilterNode():
                return self.outer_filter(kids[0], kids[1])
            case LookupNode():
                return self.lookup(kids[0], kids[1], kids[2], kids[3])
            case lqp.GroupByNode():
                return self.group(kids[0], kids[1])
            case lqp.BinaryExprNode(op=op):
                return self.binary(op.symbol, kids[0], kids[1])
            case lqp.UnaryExprNode(op=op):
                return self.unary(op.symbol, kids[0])
            case lqp.AggregateNode(op=op, output_type=t):
                return self.aggregate(op.name, kids[0], len(t.cardinality))
            case _:
                raise AssertionError(node)

    def import_plan(self, root: Node) -> Node:
        """Rebuild a whole plan through this interner (CSE when sharing)."""
        return transform_bottom_up(root, lambda node, kids: self.rebuild(node, kids))


def transform_bottom_up(root: Node, fn: Callable[[Node, tuple[Node, ...]], Node]) -> Node:
    """Rebuild every node from the leaves up, once per node (DAG-aware):
    `fn(old_node, new_children)` returns the replacement."""
    memo: dict[int, Node] = {}
    for node in walk(root):
        memo[id(node)] = fn(node, tuple(memo[id(c)] for c in children(node)))
    return memo[id(root)]


# --- Checking -----------------------------------------------------------------


def types_alpha_equal(a: NqlType, b: NqlType, injective: bool = False, fixed: Any = ()) -> bool:
    """`b` is `a` with its alignments substituted: a consistent map from
    `a`'s alignments to `b`'s. With `injective`, a renaming (alpha-equality).
    A rewrite may identify two alignments (removing `[true]` merges the
    filter's alignment with its input's), which only makes more cardinalities
    equal; no LQP invariant requires two alignments to differ."""
    # `fixed` alignments (the catalog's) must map to themselves.
    forward: dict[int, int] = {id(x): id(x) for x in fixed}
    backward: dict[int, int] = {id(x): id(x) for x in fixed}

    def same_alignment(x: Alignment, y: Alignment) -> bool:
        if forward.setdefault(id(x), id(y)) != id(y):
            return False
        return not injective or backward.setdefault(id(y), id(x)) == id(x)

    def go(s: NqlType, t: NqlType) -> bool:
        if len(s.cardinality) != len(t.cardinality):
            return False
        if not all(same_alignment(x, y) for x, y in zip(s.cardinality, t.cardinality)):
            return False
        if isinstance(s.element, StructType) and isinstance(t.element, StructType):
            if [f.name for f in s.element.fields] != [f.name for f in t.element.fields]:
                return False
            return all(
                go(f.field_type, g.field_type)
                for f, g in zip(s.element.fields, t.element.fields, strict=True)
            )
        return s.element == t.element

    return go(a, b)


def strict_equal(a: Value, b: Value) -> bool:
    """Equal values of equal Python types throughout (so 1, 1.0 and True
    differ), lists in order, structs with fields in the same order."""
    if type(a) is not type(b):
        return False
    if isinstance(a, list):
        assert isinstance(b, list)
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b))
    if isinstance(a, dict):
        assert isinstance(b, dict)
        return list(a) == list(b) and all(strict_equal(a[k], b[k]) for k in a)
    if isinstance(a, float):
        return repr(a) == repr(b)  # tells -0.0 from 0.0; nan equals nan
    return a == b
