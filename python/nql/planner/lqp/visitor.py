"""A visitor over an LQP, and the slots it visits."""

from __future__ import annotations

from abc import ABC, abstractmethod
from typing import NamedTuple, assert_never

from nql.planner import lqp


class Slot(NamedTuple):
    """One slot of an LQP node: the `attribute`, the name of the node's
    dataclass field holding the slot (`"fields"` for every projection field),
    the slot's `role` (a projection field's name, otherwise the attribute),
    and the `child` node in it."""

    attribute: str
    role: str
    child: lqp.LQPNode


def _slots(node: lqp.LQPNode) -> tuple[Slot, ...]:
    """`node`'s slots, in the order the text plan numbers them."""
    match node:
        case lqp.LiteralNode() | lqp.ScanNode():
            return ()
        case lqp.ProjectionNode(fields=fields, input=input_node):
            input_slots = (Slot("input", "input", input_node),) if input_node is not None else ()
            return input_slots + tuple(Slot("fields", name, child) for name, child in fields)
        case lqp.FieldAccessNode(producer=producer):
            return (Slot("producer", "producer", producer),)
        case lqp.LiftNode(producer=producer, donor=donor):
            return (Slot("producer", "producer", producer), Slot("donor", "donor", donor))
        case lqp.FilterNode(input=input_node, predicate=predicate):
            return (Slot("input", "input", input_node), Slot("predicate", "predicate", predicate))
        case lqp.GroupByNode(input=input_node, key=key_node):
            return (Slot("input", "input", input_node), Slot("key", "key", key_node))
        case lqp.FlattenNode(input=input_node):
            return (Slot("input", "input", input_node),)
        case lqp.BinaryExprNode(left=left, right=right):
            return (Slot("left", "left", left), Slot("right", "right", right))
        case lqp.SkipNullNode(input=input_node):
            return (Slot("input", "input", input_node),)
        case lqp.RestoreNullNode(value=value, mask=mask):
            return (Slot("value", "value", value), Slot("mask", "mask", mask))
        case lqp.DynamicFieldAccessNode(producer=producer):
            return (Slot("producer", "producer", producer),)
        case lqp.DynamicElementsNode(input=input_node):
            return (Slot("input", "input", input_node),)
        case lqp.DynamicCollectNode(value=value, shape=shape):
            return (Slot("value", "value", value), Slot("shape", "shape", shape))
        case lqp.CastNode(operand=operand) | lqp.DynamicEntriesNode(operand=operand):
            return (Slot("operand", "operand", operand),)
        case lqp.CoalesceNode(value=value, fallback=fallback):
            return (Slot("value", "value", value), Slot("fallback", "fallback", fallback))
        case (
            lqp.UnaryExprNode(operand=operand)
            | lqp.AggregateNode(operand=operand)
            | lqp.HasValueNode(operand=operand)
            | lqp.AssertPresentNode(operand=operand)
        ):
            return (Slot("operand", "operand", operand),)
        case _:
            assert_never(node)


class LQPVisitor[R](ABC):
    """Visits an LQP in post-order, each node once: `visit` visits the nodes
    in a node's slots, in the order the text plan numbers them, then calls
    `visit_node`. A node read by several slots is visited once; `visit`
    returns the cached result, so `visit_node` gets the result of the node
    in a slot by calling `visit` on it."""

    def __init__(self) -> None:
        self._results: dict[lqp.LQPNode, R] = {}

    def visit(self, node: lqp.LQPNode) -> R:
        if node in self._results:
            return self._results[node]
        node_slots = _slots(node)
        for slot in node_slots:
            self.visit(slot.child)
        result = self.visit_node(node, node_slots)
        self._results[node] = result
        return result

    @abstractmethod
    def visit_node(self, node: lqp.LQPNode, slots: tuple[Slot, ...]) -> R:
        """The result for `node`, whose `slots` have been visited; read their
        results with `self.visit`."""
