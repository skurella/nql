"""An executor that checks every node's value against the node's type."""

from collections.abc import Callable
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.types import (
    BoolType,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
    is_optional_at,
)
from nql.values import ErrorValue, Value

__test__ = False


type NullAllowed = Callable[[tuple[int, ...]], bool]


def _nowhere(_row: tuple[int, ...]) -> bool:
    return False


def conforms(
    value: Value, nql_type: NqlType, *, null_allowed: NullAllowed = _nowhere
) -> str | None:
    """Why `value` does not have type `nql_type`, or None if it does. Null
    may appear where the type is optional, and in a row (the indices of
    the lists it is in, outermost first) where `null_allowed` says so: a
    row a step on an optional value skipped, which its RestoreNullNode
    makes null. An error value may appear anywhere."""
    return _check(value, nql_type, 0, (), null_allowed)


def _check(
    value: Value, nql_type: NqlType, level: int, row: tuple[int, ...], null_allowed: NullAllowed
) -> str | None:
    if isinstance(value, ErrorValue):
        return None
    if value is None:
        if is_optional_at(nql_type, level):
            return None
        if null_allowed(row):
            return None
        return f"null at level {level} of a non-optional, in row {row}"
    if level < len(nql_type.cardinality):
        if not isinstance(value, list):
            return f"expected a list at level {level}, got {value!r}"
        for index, item in enumerate(value):
            problem = _check(item, nql_type, level + 1, (*row, index), null_allowed)
            if problem is not None:
                return problem
        return None
    match nql_type.element:
        case StructType(fields=fields):
            if not isinstance(value, dict) or list(value) != [f.name for f in fields]:
                return f"expected struct with {[f.name for f in fields]}, got {value!r}"
            for field_def in fields:
                # A field's value is in its struct's row.
                problem = _check(value[field_def.name], field_def.field_type, 0, row, null_allowed)
                if problem is not None:
                    return f"{field_def.name}: {problem}"
            return None
        case IntType():
            ok = type(value) is int
        case FloatType():
            ok = type(value) is float
        case BoolType():
            ok = type(value) is bool
        case TextType() | TimestampType():
            ok = type(value) is str
        case _:
            assert_never(nql_type.element)
    return None if ok else f"{value!r} is not a {type(nql_type.element).__name__}"


class _PendingSkips(LQPVisitor[frozenset[lqp.AssumePresentNode]]):
    """Per node, the AssumePresentNodes it is computed over whose
    RestoreNullNode is not yet applied: in a row where the value one of them
    types present is null, the node's value may be null whatever its type,
    since the RestoreNullNode makes that row null."""

    def visit_node(
        self, node: lqp.LQPNode, slots: tuple[Slot, ...]
    ) -> frozenset[lqp.AssumePresentNode]:
        match node:
            case lqp.AssumePresentNode(input=input_node):
                return self.visit(input_node) | {node}
            case lqp.RestoreNullNode(value=value, mask=mask, depth=depth):

                def restored_here(skip: lqp.AssumePresentNode) -> bool:
                    """Whether this node makes the rows `skip` made present
                    null again: it masks the same value at the same depth."""
                    return skip.input is mask and skip.depth == depth

                pending = self.visit(value)
                restored = frozenset(filter(restored_here, pending))
                return (pending - restored) | self.visit(mask)
            case _:
                return frozenset[lqp.AssumePresentNode]().union(
                    *(self.visit(slot.child) for slot in slots)
                )


class TypeCheckedExecutor(Executor):
    """Checks the value of every node it evaluates against the node's type."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        super().__init__(catalog)
        self._pending_skips = _PendingSkips()

    def execute(self, node: lqp.LQPNode) -> Value:
        assert not self._pending_skips.visit(node), "a skipped row's nulls reach the result"
        return super().execute(node)

    def _eval(self, node: lqp.LQPNode) -> Value:
        value = super()._eval(node)
        skips = self._pending_skips.visit(node)

        def null_allowed(row: tuple[int, ...]) -> bool:
            return any(self._skipped(skip, row) for skip in skips)

        problem = conforms(value, node.output_type, null_allowed=null_allowed)
        assert problem is None, f"{type(node).__name__}: {problem}"
        return value

    def _skipped(self, skip: lqp.AssumePresentNode, row: tuple[int, ...]) -> bool:
        """Whether `row`, or a row it is in, is one where the value `skip`
        types present is null: walking the value down `row`, up to `skip`'s
        depth, meets null or an error value."""
        value = self._value(skip.input)
        for index in row[: skip.depth]:
            match value:
                case None | ErrorValue():
                    return True
                case list():
                    value = value[index]
                case _:
                    raise AssertionError(f"a skipped value's row {row} is past its lists")
        if len(row) < skip.depth:
            # A row above the skipped depth: a list, never skipped as a whole.
            return False
        match value:
            case None | ErrorValue():
                return True
            case _:
                return False
