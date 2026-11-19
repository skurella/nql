"""The declarations of functions and operators: their parameters, how
each is typed and, for operators and aggregates, how each is applied. The
LQP builder types calls and operators through them, and a list function
builds its own LQP node; LQP nodes hold them, so the executor applies them
without a catalog."""

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass
from enum import Enum
from typing import ClassVar, Protocol

from nql.errors import AnnotationError, singleton_message
from nql.planner import lqp
from nql.span import Span
from nql.types import (
    Alignment,
    Cardinality,
    ElementType,
    FieldDef,
    NqlType,
    StructType,
    struct_element,
)
from nql.values import Value


class Default(Enum):
    """An argument the LQP builder supplies when a call leaves out a
    parameter."""

    # The whole element, the `{*}` body: group's `by:` key.
    ALL_FIELDS = "all_fields"


class Scoping(Enum):
    """Where a parameter's argument is evaluated. A function asks for each
    argument through the `CallSite` method of its scoping, and the builder
    checks the two agree."""

    # In the call's own scope: one value per row of the call's context K.
    VALUE = "value"
    # A struct literal, evaluated once per element of a list the function
    # names, like the body of a projection over that list.
    ELEMENT_BODY = "element_body"


@dataclass(frozen=True)
class NamedParameter:
    """A parameter passed by name, the argument a call that leaves it out
    takes, and where its argument is evaluated. A body's `example` is shown
    when the argument is not a struct literal."""

    name: str
    default: Default
    scoping: Scoping = Scoping.VALUE
    example: str = ""

    def __post_init__(self) -> None:
        if self.scoping is Scoping.ELEMENT_BODY:
            assert self.example, f"body parameter {self.name!r} needs an example"


class CallSite(Protocol):
    """A call of a list function, as the function's `build` sees it: the
    call's span and context K, and its arguments, each built when the
    function asks for it, in the scoping its parameter declares. A function
    asks for each written argument exactly once."""

    @property
    def span(self) -> Span: ...

    @property
    def context(self) -> Cardinality: ...

    def value(self, name: str) -> lqp.LQPNode:
        """The LQP of a `VALUE` argument."""
        ...

    def element_body(
        self, name: str, input_lqp: lqp.LQPNode
    ) -> tuple[lqp.ProjectionNode, dict[str, Span]]:
        """The projection of an `ELEMENT_BODY` argument evaluated once per
        element of `input_lqp`, and per output field the span of the item that
        produced it."""
        ...


@dataclass(frozen=True)
class BinaryOp:
    """`resolve` types one pair of elements: it takes the operands' element
    types and returns the result's element type, or None if the operator
    does not apply. The result cardinality is decided separately, by the
    LQP builder."""

    symbol: str
    resolve: Callable[[ElementType, ElementType], ElementType | None]
    apply: Callable[[Value, Value], Value]


@dataclass(frozen=True)
class UnaryOp:
    """`resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the operator does not
    apply. The result has the operand's cardinality, which the LQP builder
    applies."""

    symbol: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[Value], Value]


@dataclass(frozen=True)
class ListFunction(ABC):
    """A function that takes its input whole at its enclosing context K. Each
    subclass is one way the planner and executor handle such a function, and
    declares the parameters all its instances share: positional ones, passed
    by position only, then named ones. Positional parameters are values
    (`Scoping.VALUE`).

    `build` types a call and builds its LQP node. It asks the call for each
    argument when it needs it, so it decides the order of its checks."""

    name: str

    positional_parameters: ClassVar[tuple[str, ...]]
    named_parameters: ClassVar[tuple[NamedParameter, ...]] = ()

    @abstractmethod
    def build(self, call: CallSite) -> lqp.LQPNode: ...


@dataclass(frozen=True)
class AggregateFunction(ListFunction):
    """Folds every axis of its operand past K into one value per row of K.
    The aggregates differ only in the data below; the planner and executor
    handle all of them with the same code.

    `resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the aggregate does not
    apply. `apply` folds a flat list of element values to one result value;
    the executor walks K and concatenates the folded axes.

    Folding several axes into one flat list is order-independent only
    because all implemented aggregates are commutative; an order-sensitive
    aggregate would see values outermost axis first."""

    positional_parameters = ("operand",)

    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[list[Value]], Value]

    def build(self, call: CallSite) -> lqp.LQPNode:
        """
        An aggregate's result is at its context K: the cardinality of the
        innermost enclosing projection, value projection, filter predicate or
        `group` `by:` body (`()` at top level). Its operand starts with K, and
        it folds every axis of the operand past K; there must be at least one.

        - top level, `sum(courses.lectures.week)`: `(C, L)` → `()`
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(C, S)` → `(C,)`
        - error: `sum(sum(courses.lectures.week))`, the inner sum is already `()`
        """
        # Fold the operand's axes past the enclosing context.
        operand = call.value("operand")
        operand_type = operand.output_type
        cardinality = call.context
        if len(operand_type.cardinality) <= len(cardinality):
            raise AnnotationError(
                f"aggregate '{self.name}' operand has nothing to fold"
                " beneath the enclosing context",
                call.span,
            )

        # Type one element through the function.
        element_type = self.resolve(operand_type.element)
        if element_type is None:
            raise AnnotationError(
                f"aggregate '{self.name}' not supported for this type",
                call.span,
            )
        return lqp.AggregateNode(
            output_type=NqlType(element_type, cardinality),
            function=self,
            operand=operand,
        )


@dataclass(frozen=True)
class GroupFunction(ListFunction):
    """Partitions the rows of its input past K by a key, `group`."""

    positional_parameters = ("input",)
    named_parameters = (
        NamedParameter("by", Default.ALL_FIELDS, Scoping.ELEMENT_BODY, example="{status}"),
    )

    def build(self, call: CallSite) -> lqp.LQPNode:
        """`group(x, by: {k1, k2})`. The `by:` struct literal is the key: it
        is evaluated per element of `x` like the body of `x.{...}`, and
        elements with equal keys form a group. Each output row is the key's
        fields spliced next to `value`. Without `by:` the key is the whole
        element, as with `by: {*}`: `group` finds distinct elements and
        `value` holds each one's occurrences.

        `group` takes its input as it is at the enclosing context K: every
        axis of `x` past K is concatenated into one list of elements, which
        the groups partition, once per row of K. At top level
        `group(courses.lectures, by: {week})` groups all lectures by week, not
        each course's; inside `courses.{...}`, `group(lectures, by: {week})`
        groups each course's.

        `value` rows are the elements without the fields the key carries:
        an element field is dropped when `by:` has a field of that name
        (docs/query-language.md, Group)."""
        input_lqp = call.value("input")
        input_type = input_lqp.output_type
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("group requires a struct", call.span)
        input_struct = input_type.element
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(call.context):
            raise AnnotationError(singleton_message("group", call.context), call.span)

        # Evaluate the key per element.
        key_lqp, key_spans = call.element_body("by", input_lqp=input_lqp)
        key_struct = struct_element(key_lqp.output_type)

        # A key cannot be named `value`, whether written out or expanded by `*`.
        if key_struct.has_field("value"):
            raise AnnotationError(
                "group key 'value' conflicts with group value field", key_spans["value"]
            )

        # A key named like an element field must be that field, because the
        # field is dropped from `value` rows. This is not a limit of the
        # language: such a key could be computed fine. It guards against a
        # key that silently replaces the element field the user meant to keep.
        # The key's plan decides, however it is spelled: `grade`,
        # `it.grade`, or a sibling that reads it.
        def is_element_field(name: str, key_field: lqp.LQPNode) -> bool:
            match key_field:
                case lqp.FieldAccessNode(producer=producer, field_name=field_name):
                    return producer is input_lqp and field_name == name
                case _:
                    return False

        for name, key_field in key_lqp.fields:
            if input_struct.has_field(name) and not is_element_field(name, key_field):
                raise AnnotationError(
                    f"group key {name!r} is not a pure field reference; give the key"
                    " another name, e.g. {k: ...}",
                    key_spans[name],
                )

        # Splice the key next to `value`, which drops the fields the key carries.
        key_names = {key_field.name for key_field in key_struct.fields}
        value_type = NqlType(
            StructType(fields=tuple(f for f in input_struct.fields if f.name not in key_names)),
            cardinality=(Alignment(),),
        )
        # Every axis of the input past the context is concatenated into one
        # list of rows, which the groups partition.
        output_cardinality = (*call.context, Alignment())
        output_struct = StructType(
            fields=(*key_struct.fields, FieldDef(name="value", field_type=value_type))
        )
        return lqp.GroupByNode(
            output_type=NqlType(output_struct, cardinality=output_cardinality),
            input=input_lqp,
            key=key_lqp,
        )


@dataclass(frozen=True)
class FlattenFunction(ListFunction):
    """Concatenates every axis of its input past K into one list, `flatten`."""

    positional_parameters = ("input",)

    def build(self, call: CallSite) -> lqp.LQPNode:
        """`flatten(x)` concatenates every axis of `x` past the enclosing
        context K into one list, with a fresh alignment, once per row of K.
        `x` needs at least two axes past K: with one it is already a list per
        row of K, and there is nothing to flatten.

        - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` → `(F,)`
        - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` → `(D, F)`
        - error: `flatten(students)`, one axis past K
        """
        input_lqp = call.value("input")
        input_type = input_lqp.output_type
        context = call.context
        if len(input_type.cardinality) - len(context) < 2:
            raise AnnotationError(
                "flatten input has nothing to flatten beneath the enclosing context;"
                " it needs a nested list",
                call.span,
            )
        return lqp.FlattenNode(
            output_type=NqlType(input_type.element, (*context, Alignment())),
            input=input_lqp,
        )
