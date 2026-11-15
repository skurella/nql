"""A top-down demand pass: dead-field elimination.

Normalizing constructors rewrite a node when it is built, before any
consumer exists, so they cannot drop what no consumer reads. This pass
computes, for every node, the *demand* of its consumers and rebuilds
projections without the fields nobody demands.

A demand is `ALL` (the whole value) or a dict from field name to the demand
on that field; the empty dict demands only the value's shape (its list
lengths), as a lift's donor or a `count` does. Demands from several
consumers of a shared node are merged.
"""

from __future__ import annotations

from typing import Any

from nql.optimizer.core import Interner, Node, OuterFilterNode, children, transform_bottom_up, walk
from nql.planner import lqp
from nql.types import struct_element

ALL = "ALL"
type Demand = str | dict[str, Any]


def merge(a: Demand | None, b: Demand) -> Demand:
    if a is None:
        return b
    if a == ALL or b == ALL:
        return ALL
    assert isinstance(a, dict) and isinstance(b, dict)
    out = dict(a)
    for k, v in b.items():
        out[k] = merge(out.get(k), v)
    return out


def demands(root: Node) -> dict[int, Demand]:
    """Demand per node id, consumers before producers."""
    order = list(walk(root))[::-1]  # parents before children
    demand: dict[int, Demand] = {id(root): ALL}

    def give(node: Node, d: Demand) -> None:
        demand[id(node)] = merge(demand.get(id(node)), d)

    for node in order:
        d = demand.get(id(node))
        if d is None:
            continue
        match node:
            case lqp.FieldAccessNode(producer=x, field_name=f):
                give(x, {f: d})
            case lqp.ProjectionNode(fields=fields, input=input_node):
                for name, child in fields:
                    if d == ALL:
                        give(child, ALL)
                    elif name in d:
                        give(child, d[name])
                if input_node is not None:
                    give(input_node, {})
            case lqp.LiftNode(producer=p, donor=donor):
                give(p, d)
                give(donor, {})
            case lqp.FilterNode(input=x, predicate=pred) | OuterFilterNode(input=x, predicate=pred):
                give(x, d)
                give(pred, ALL)
            case lqp.GroupByNode(input=x, key=key):
                # Every key field decides the groups.
                give(key, ALL)
                if d == ALL:
                    give(x, ALL)
                else:
                    key_names = {f.name for f in struct_element(key.output_type).fields}
                    value_demand = d.get("value", {})
                    if value_demand == ALL:
                        names = [
                            f.name
                            for f in struct_element(x.output_type).fields
                            if f.name not in key_names
                        ]
                        give(x, {n: ALL for n in names})
                    else:
                        give(x, {k: v for k, v in value_demand.items() if k not in key_names})
            case lqp.AggregateNode(op=op, operand=x):
                give(x, {} if op.name == "count" else ALL)
            case _:
                for child in children(node):
                    give(child, ALL)
    return demand


def prune_fields(root: Node, mk: Interner | None = None) -> tuple[Node, int]:
    """Rebuild every projection without its undemanded fields; types above
    are re-inferred. Returns the plan and the number of fields dropped."""
    mk = mk or Interner()
    demand = demands(root)
    dropped = 0

    def fn(node: Node, kids: tuple[Node, ...]) -> Node:
        nonlocal dropped
        d = demand.get(id(node))
        if d is None:
            # Read only through a dropped field: not in the new plan, and
            # rebuilding it against pruned inputs could read a dropped field.
            return node
        if isinstance(node, lqp.ProjectionNode) and isinstance(d, dict):
            names = [name for name, _ in node.fields]
            field_kids = kids[: len(names)]
            kept = tuple((n, k) for n, k in zip(names, field_kids, strict=True) if n in d)
            dropped += len(names) - len(kept)
            new_input = kids[len(names)] if node.input is not None else None
            return mk.projection(kept, new_input)
        return mk.rebuild(node, kids)

    return transform_bottom_up(root, fn), dropped


def optimize_with_pruning(root: Node) -> tuple[Node, dict[str, Any]]:
    """Normalize, prune dead fields, normalize again."""
    from nql.optimizer.passes import optimize_normalizing

    root, stats1 = optimize_normalizing(root)
    root, dropped = prune_fields(root)
    root, stats2 = optimize_normalizing(root)
    return root, {"dropped_fields": dropped}
