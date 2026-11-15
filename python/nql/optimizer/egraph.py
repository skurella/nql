"""Approach C: an e-graph with equality saturation (egg-style), running the
pattern-language rules of `rules_dsl`.

- E-classes in a union-find; e-nodes are `(kind, params, child classes)`;
  a hashcons gives congruence closure on `rebuild`.
- Analysis: every class has a type. A merge says two values are equal, so
  their types must agree: the merge unifies their alignments in a second
  union-find (alignments are compile-time tokens; equal values have equal
  shapes). `Filter(x, true) = x` thus identifies the filter's minted
  alignment with x's.
- Rules are e-matched (one alternative per e-node of a class), guards read
  canonical class types, replacements are built through this e-graph's
  constructors, which `Constructors` in `pattern.py` describes.
- Extraction picks one e-node per class by a cost (tree size by default),
  and rebuilds an LQP whose nodes carry their class's canonical type. An
  e-node whose LQP node would break an invariant under that type (a filter
  whose minted alignment got identified with its input's) is not
  extractable.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass, field, replace
from typing import Any

from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.optimizer.core import (
    Node,
    OuterFilterNode,
    canonical_literal,
    children,
    literal_element,
    params,
    walk,
)
from nql.optimizer.core import kind as node_kind
from nql.optimizer.pattern import Match, Rule, _kind_matches, instantiate, match
from nql.planner import lqp
from nql.types import (
    Alignment,
    Cardinality,
    FieldDef,
    NqlType,
    StructType,
    effective_field_type,
    relative_field_type,
    struct_element,
)

type ClassId = int
type ENode = tuple[str, tuple[Any, ...], tuple[ClassId, ...]]


@dataclass
class EClass:
    id: ClassId
    nodes: list[ENode] = field(default_factory=list)
    type: NqlType | None = None


class EGraph:
    def __init__(self) -> None:
        self.parent: list[ClassId] = []
        self.classes: dict[ClassId, EClass] = {}
        self.hashcons: dict[ENode, ClassId] = {}
        self.alignment_parent: dict[int, Alignment] = {}
        self._minted: dict[Any, tuple[Alignment, ...]] = {}
        self.unions = 0
        # Every alignment whose id is a key in alignment_parent, kept alive
        # so ids are never reused.
        self._alive: list[Alignment] = []
        self._minted_ids: set[int] = set()
        self.dirty = False

    # --- union-finds ---

    def find(self, c: ClassId) -> ClassId:
        while self.parent[c] != c:
            self.parent[c] = self.parent[self.parent[c]]
            c = self.parent[c]
        return c

    def _link(self, x: Alignment, y: Alignment) -> None:
        """Identify two canonical alignments. An alignment from outside the
        e-graph (the catalog's, or one the builder minted) stays the
        representative, so a merge never renames a catalog alignment in the
        extracted plan's types."""
        if id(y) in self._minted_ids and id(x) not in self._minted_ids:
            x, y = y, x
        self.alignment_parent[id(x)] = y
        self._alive += [x, y]

    def canon_alignment(self, a: Alignment) -> Alignment:
        while id(a) in self.alignment_parent:
            a = self.alignment_parent[id(a)]
        return a

    def canon_type(self, t: NqlType) -> NqlType:
        cardinality = tuple(self.canon_alignment(a) for a in t.cardinality)
        element = t.element
        if isinstance(element, StructType):
            element = StructType(
                tuple(FieldDef(f.name, self.canon_type(f.field_type)) for f in element.fields)
            )
        return NqlType(element, cardinality)

    def _unify(self, s: NqlType, t: NqlType) -> None:
        assert len(s.cardinality) == len(t.cardinality), (s, t)
        for x, y in zip(s.cardinality, t.cardinality, strict=True):
            x, y = self.canon_alignment(x), self.canon_alignment(y)
            if x is not y:
                self._link(x, y)
        if isinstance(s.element, StructType):
            assert isinstance(t.element, StructType)
            assert [f.name for f in s.element.fields] == [f.name for f in t.element.fields]
            for f, g in zip(s.element.fields, t.element.fields, strict=True):
                self._unify(f.field_type, g.field_type)
        else:
            assert s.element == t.element, (s, t)

    def type_of(self, c: ClassId) -> NqlType:
        t = self.classes[self.find(c)].type
        assert t is not None
        return self.canon_type(t)

    # --- adding and merging ---

    def canonicalize(self, n: ENode) -> ENode:
        return (n[0], n[1], tuple(self.find(c) for c in n[2]))

    def add(self, n: ENode) -> ClassId:
        n = self.canonicalize(n)
        existing = self.hashcons.get(n)
        if existing is not None:
            return self.find(existing)
        c = len(self.parent)
        self.parent.append(c)
        self.classes[c] = EClass(c, [n], self._infer(n))
        self.hashcons[n] = c
        return c

    def union(self, a: ClassId, b: ClassId) -> ClassId:
        a, b = self.find(a), self.find(b)
        if a == b:
            return a
        self.unions += 1
        self.dirty = True
        ca, cb = self.classes[a], self.classes[b]
        if len(ca.nodes) < len(cb.nodes):
            a, b, ca, cb = b, a, cb, ca
        assert ca.type is not None and cb.type is not None
        self._unify(ca.type, cb.type)
        self.parent[b] = a
        ca.nodes.extend(cb.nodes)
        del self.classes[b]
        return a

    def rebuild(self) -> None:
        """Restore congruence: e-nodes equal after canonicalization are in
        one class."""
        self._recanon_minted()
        while self.dirty:
            self.dirty = False
            self.hashcons = {}
            for c in list(self.classes):
                if c not in self.classes:
                    continue
                cls = self.classes[c]
                cls.nodes = list(dict.fromkeys(self.canonicalize(n) for n in cls.nodes))
                for n in cls.nodes:
                    other = self.hashcons.get(n)
                    if other is not None and self.find(other) != self.find(c):
                        self.union(other, c)
                    self.hashcons[n] = self.find(c)

    def node_count(self) -> int:
        return sum(len(c.nodes) for c in self.classes.values())

    # --- type inference ---

    def _canon_key(self, key: Any) -> Any:
        if key[0] == "Filter":
            return ("Filter", self.find(key[1]), tuple(self.canon_alignment(a) for a in key[2]))
        return ("Group", self.find(key[1]), self.find(key[2]))

    def _recanon_minted(self) -> None:
        """Minted alignments are a function of their key (`mint(pred,
        prefix)`); when merges make two keys equal, unify what they minted:
        congruence closure for alignments."""
        while True:
            table: dict[Any, tuple[Alignment, ...]] = {}
            unified = False
            for key, minted in self._minted.items():
                ck = self._canon_key(key)
                if ck in table:
                    for x, y in zip(table[ck], minted, strict=True):
                        x, y = self.canon_alignment(x), self.canon_alignment(y)
                        if x is not y:
                            self._link(y, x)
                            unified = True
                else:
                    table[ck] = minted
            self._minted = table
            if not unified:
                return

    def _mint(self, key: Any, n: int) -> tuple[Alignment, ...]:
        key = self._canon_key(key)
        if key not in self._minted:
            self._recanon_minted()
        if key not in self._minted:
            self._minted[key] = tuple(Alignment() for _ in range(n))
            self._minted_ids.update(id(a) for a in self._minted[key])
        return self._minted[key]

    def _infer(self, n: ENode) -> NqlType:
        k, ps, kids = n
        ts = [self.type_of(c) for c in kids]
        match k:
            case "Literal":
                return NqlType(literal_element(ps[1]))
            case "Scan":
                return ps[1]
            case "FieldAccess":
                field_type = struct_element(ts[0]).get_field(ps[0]).field_type
                return effective_field_type(field_type, ts[0].cardinality)
            case "Lift":
                return NqlType(ts[0].element, ts[1].cardinality + ts[0].cardinality[ps[0] :])
            case "BinaryExpr":
                element = BINARY_OPS[ps[0]].resolve(ts[0].element, ts[1].element)
                assert element is not None
                return NqlType(element, ts[0].cardinality)
            case "UnaryExpr":
                element = UNARY_OPS[ps[0]].resolve(ts[0].element)
                assert element is not None
                return NqlType(element, ts[0].cardinality)
            case "Aggregate":
                element = AGGREGATE_OPS[ps[0]].resolve(ts[0].element)
                assert element is not None
                return NqlType(element, ts[0].cardinality[: ps[1]])
            case "Projection":
                names, has_input = ps
                cardinality: Cardinality = ts[-1].cardinality if has_input else ()
                struct = StructType(
                    tuple(
                        FieldDef(name, relative_field_type(t, cardinality))
                        for name, t in zip(names, ts, strict=False)
                    )
                )
                return NqlType(struct, cardinality)
            case "Filter" | "OuterFilter":
                t, pred_depth = ts[0], len(ts[1].cardinality)
                (minted,) = self._mint(
                    ("Filter", self.find(kids[1]), t.cardinality[:pred_depth]), 1
                )
                cardinality = (
                    *t.cardinality[: pred_depth - 1],
                    minted,
                    *t.cardinality[pred_depth:],
                )
                return NqlType(t.element, cardinality)
            case "GroupBy":
                groups, values = self._mint(("Group", kids[0], kids[1]), 2)
                input_struct = struct_element(ts[0])
                key_struct = struct_element(ts[1])
                key_names = {f.name for f in key_struct.fields}
                value_type = NqlType(
                    StructType(tuple(f for f in input_struct.fields if f.name not in key_names)),
                    (values,),
                )
                return NqlType(
                    StructType((*key_struct.fields, FieldDef("value", value_type))),
                    (*ts[0].cardinality[:-1], groups),
                )
        raise AssertionError(k)

    # --- constructors (the API rules build with) ---

    def literal(self, value: Any) -> ClassId:
        value = canonical_literal(value)
        return self.add(("Literal", (type(value).__name__, value, repr(value)), ()))

    def scan(self, key: str, t: NqlType) -> ClassId:
        return self.add(("Scan", (key, t), ()))

    def field_access(self, producer: ClassId, name: str) -> ClassId:
        return self.add(("FieldAccess", (name,), (producer,)))

    def lift(self, producer: ClassId, donor: ClassId, zip_depth: int) -> ClassId:
        return self.add(("Lift", (zip_depth,), (producer, donor)))

    def binary(self, symbol: str, left: ClassId, right: ClassId) -> ClassId:
        return self.add(("BinaryExpr", (symbol,), (left, right)))

    def unary(self, symbol: str, operand: ClassId) -> ClassId:
        return self.add(("UnaryExpr", (symbol,), (operand,)))

    def aggregate(self, name: str, operand: ClassId, context_depth: int) -> ClassId:
        return self.add(("Aggregate", (name, context_depth), (operand,)))

    def projection(
        self, fields: tuple[tuple[str, ClassId], ...], input_node: ClassId | None
    ) -> ClassId:
        names = tuple(name for name, _ in fields)
        kids = tuple(c for _, c in fields)
        if input_node is not None:
            kids = (*kids, input_node)
        return self.add(("Projection", (names, input_node is not None), kids))

    def filter(self, input_node: ClassId, predicate: ClassId) -> ClassId:
        return self.add(("Filter", (), (input_node, predicate)))

    def outer_filter(self, input_node: ClassId, predicate: ClassId) -> ClassId:
        if len(self.type_of(predicate).cardinality) == len(self.type_of(input_node).cardinality):
            return self.filter(input_node, predicate)
        return self.add(("OuterFilter", (), (input_node, predicate)))

    def group(self, input_node: ClassId, key: ClassId) -> ClassId:
        return self.add(("GroupBy", (), (input_node, key)))

    def literal_value(self, c: ClassId) -> Any:
        for k, ps, _ in self.classes[self.find(c)].nodes:
            if k == "Literal":
                return ps[1]
        return None

    def as_field_access(self, c: ClassId) -> tuple[ClassId, str] | None:
        for k, ps, kids in self.classes[self.find(c)].nodes:
            if k == "FieldAccess":
                return kids[0], ps[0]
        return None

    def same(self, a: ClassId, b: ClassId) -> bool:
        return self.find(a) == self.find(b)

    # --- import ---

    def add_plan(self, root: Node) -> ClassId:
        memo: dict[int, ClassId] = {}
        for node in walk(root):
            kids = tuple(memo[id(c)] for c in children(node))
            k = node_kind(node)
            ps: tuple[Any, ...]
            match node:
                case lqp.ScanNode(key=key, output_type=t):
                    ps = (key, t)
                case lqp.ProjectionNode():
                    ps = params(node)
                case _:
                    ps = params(node)
            c = self.literal(node.value) if k == "Literal" else self.add((k, ps, kids))
            assert _alpha(self.type_of(c), node.output_type), (k, self.type_of(c), node.output_type)
            memo[id(node)] = c
        return memo[id(root)]


def _alpha(a: NqlType, b: NqlType) -> bool:
    from nql.optimizer.core import types_alpha_equal

    return types_alpha_equal(b, a)


# --- e-matching access ---


class EGraphAccess:
    def __init__(self, g: EGraph) -> None:
        self.g = g

    def alternatives(
        self, term: ClassId
    ) -> Iterator[tuple[str, dict[str, Any], tuple[Any, ...], Any]]:
        for n in list(self.g.classes[self.g.find(term)].nodes):
            k, ps, kids = n
            yield k, _param_dict(k, ps), kids, n

    def same(self, a: ClassId, b: ClassId) -> bool:
        return self.g.find(a) == self.g.find(b)


def _param_dict(k: str, ps: tuple[Any, ...]) -> dict[str, Any]:
    match k:
        case "Literal":
            return {"value": ps[1]}
        case "Scan":
            return {"key": ps[0]}
        case "FieldAccess":
            return {"field": ps[0]}
        case "Lift":
            return {"zip": ps[0]}
        case "BinaryExpr" | "UnaryExpr":
            return {"op": ps[0]}
        case "Aggregate":
            return {"op": ps[0], "depth": ps[1]}
        case "Projection":
            return {"_names": ps[0]}
    return {}


# --- saturation ---


@dataclass
class SaturationReport:
    iterations: int = 0
    saturated: bool = False
    stop_reason: str = ""
    enodes: int = 0
    classes: int = 0
    matches: int = 0
    attempts: int = 0
    fired: dict[str, int] = field(default_factory=dict)


def saturate(
    g: EGraph,
    rules: Sequence[Rule],
    max_iterations: int = 30,
    max_enodes: int = 20_000,
) -> SaturationReport:
    report = SaturationReport()
    access = EGraphAccess(g)
    for iteration in range(max_iterations):
        report.iterations = iteration + 1
        # Search: collect every match first, then apply (egg's two phases).
        found: list[tuple[Rule, ClassId, dict[str, Any]]] = []
        for c in list(g.classes):
            kinds = {n[0] for n in g.classes[c].nodes} if c in g.classes else set()
            for rule in rules:
                # Count an attempt as Cascades does: after the root kind check.
                if not any(_kind_matches(rule.lhs.kind, k) for k in kinds):
                    continue
                report.attempts += 1
                for env in match(rule.lhs, c, access, {"self": c}):
                    found.append((rule, c, env))
        before = (g.node_count(), len(g.classes), g.unions)
        for rule, c, env in found:
            m = Match(env, g)
            if rule.guard is not None and not rule.guard(m):
                continue
            rhs = rule.rhs
            result = rhs(m) if callable(rhs) and not hasattr(rhs, "kind") else instantiate(rhs, m)
            if result is None:
                continue
            report.matches += 1
            if g.find(result) != g.find(c):
                report.fired[rule.name] = report.fired.get(rule.name, 0) + 1
                g.union(c, result)
            if g.node_count() > max_enodes:
                break
        g.rebuild()
        after = (g.node_count(), len(g.classes), g.unions)
        if g.node_count() > max_enodes:
            report.stop_reason = "node limit"
            break
        if after == before:
            report.saturated = True
            report.stop_reason = "saturated"
            break
    else:
        report.stop_reason = "iteration limit"
    report.enodes = g.node_count()
    report.classes = len(g.classes)
    return report


# --- extraction ---


def _extractable(g: EGraph, c: ClassId, n: ENode) -> bool:
    """False for an e-node whose LQP node would not mint a fresh alignment
    under the class's canonical type."""
    k, _, kids = n
    if k not in ("Filter", "OuterFilter", "GroupBy"):
        return True
    out = g.type_of(c).cardinality
    inp = g.type_of(kids[0]).cardinality
    axis = len(g.type_of(kids[1]).cardinality) - 1 if k != "GroupBy" else len(inp) - 1
    return out[axis] is not inp[axis]


type CostFn = Callable[[EGraph, ClassId, ENode, Callable[[ClassId], float]], float]


def tree_size(g: EGraph, c: ClassId, n: ENode, cost: Callable[[ClassId], float]) -> float:
    return 1 + sum(cost(k) for k in n[2])


def depth_weighted(fan_out: float = 4.0) -> CostFn:
    """A stats-free work estimate: a node at a cardinality of depth n costs
    fan_out ** n (every axis assumed to have `fan_out` elements per list).
    Tree-shaped: a class used twice is counted twice."""

    def cost_fn(g: EGraph, c: ClassId, n: ENode, cost: Callable[[ClassId], float]) -> float:
        own = fan_out ** len(g.type_of(c).cardinality)
        return own + sum(cost(k) for k in n[2])

    return cost_fn


def extract(g: EGraph, root: ClassId, cost_fn: CostFn = tree_size) -> Node:
    best: dict[ClassId, tuple[float, ENode]] = {}

    def cost(c: ClassId) -> float:
        entry = best.get(g.find(c))
        return entry[0] if entry else float("inf")

    changed = True
    while changed:
        changed = False
        for c, cls in g.classes.items():
            for n in cls.nodes:
                if not _extractable(g, c, n):
                    continue
                total = cost_fn(g, c, n, cost)
                if total < cost(c):
                    best[c] = (total, n)
                    changed = True

    built: dict[ClassId, Node] = {}

    def build(c: ClassId) -> Node:
        c = g.find(c)
        if c in built:
            return built[c]
        assert c in best, "class has no extractable term"
        _, (k, ps, kids) = best[c]
        t = g.type_of(c)
        ks = [build(kid) for kid in kids]
        node: Node
        match k:
            case "Literal":
                node = lqp.LiteralNode(t, ps[1])
            case "Scan":
                node = lqp.ScanNode(t, ps[0])
            case "FieldAccess":
                node = lqp.FieldAccessNode(t, ks[0], ps[0])
            case "Lift":
                node = lqp.LiftNode(t, ks[0], ks[1], ps[0])
            case "BinaryExpr":
                node = lqp.BinaryExprNode(t, BINARY_OPS[ps[0]], ks[0], ks[1])
            case "UnaryExpr":
                node = lqp.UnaryExprNode(t, UNARY_OPS[ps[0]], ks[0])
            case "Aggregate":
                node = lqp.AggregateNode(t, AGGREGATE_OPS[ps[0]], ks[0])
            case "Projection":
                names, has_input = ps
                fields = tuple(zip(names, ks[: len(names)], strict=True))
                node = lqp.ProjectionNode(t, fields, ks[-1] if has_input else None)
            case "Filter":
                node = lqp.FilterNode(t, ks[0], ks[1])
            case "OuterFilter":
                node = OuterFilterNode(t, ks[0], ks[1])
            case "GroupBy":
                node = lqp.GroupByNode(t, ks[0], ks[1])
            case _:
                raise AssertionError(k)
        built[c] = node
        return node

    return build(root)


def optimize_egraph(
    root: Node,
    rules: Sequence[Rule] | None = None,
    max_iterations: int = 30,
    max_enodes: int = 20_000,
    cost_fn: CostFn = tree_size,
) -> tuple[Node, dict[str, Any]]:
    from nql.optimizer.rules_dsl import RULES

    g = EGraph()
    c = g.add_plan(root)
    report = saturate(g, RULES if rules is None else rules, max_iterations, max_enodes)
    out = extract(g, c, cost_fn)
    return out, {
        "iterations": report.iterations,
        "attempts": report.attempts,
        "stop": report.stop_reason,
        "enodes": report.enodes,
        "classes": report.classes,
        "fired": report.fired,
    }


__all__ = ["EGraph", "extract", "optimize_egraph", "replace", "saturate"]
