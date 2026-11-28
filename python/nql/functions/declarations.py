"""The declarations of list functions: their parameters, and how each is
typed and builds its LQP node. The LQP builder types a call through them;
what a node holds for the executor is in `nql.functions.kernels`."""

from abc import ABC, abstractmethod
from dataclasses import dataclass, field
from enum import Enum
from typing import ClassVar

from nql.errors import AnnotationError, UnsupportedError, singleton_message
from nql.functions.kernels import Aggregate
from nql.planner import lqp
from nql.planner.lqp.optional import skipping_null
from nql.span import Span
from nql.types import (
    BoolType,
    DynamicType,
    FieldDef,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    optional_at,
    optional_from,
    struct_element,
)
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted


class Default(Enum):
    """An argument the LQP builder supplies when a call leaves out a
    parameter."""

    # The whole element, the `{*}` struct: group's `by:` key.
    ALL_FIELDS = "all_fields"
    # The applied-to list as `value`, the `{value: it}` struct: group's `into:`.
    IT_AS_VALUE = "it_as_value"


class Scoping(Enum):
    """Where a parameter's argument is evaluated. A function asks for each
    argument through the `Call` method of its scoping, and the builder
    checks the two agree."""

    # In the call's own scope: one value per row of the call's context K.
    VALUE = "value"
    # A function of an element, which the callee applies to each element of
    # a list it names, like the struct of a projection over that list.
    FUNCTION = "function"


@dataclass(frozen=True)
class Parameter:
    """A parameter, and where its argument is evaluated. A `FUNCTION`
    argument is a struct; its `example` is shown when it is not."""

    name: str
    scoping: Scoping = field(default=Scoping.VALUE, kw_only=True)
    example: str = field(default="", kw_only=True)

    def __post_init__(self) -> None:
        if self.scoping is Scoping.FUNCTION:
            assert self.example, f"function parameter {self.name!r} needs an example"


@dataclass(frozen=True)
class NamedParameter(Parameter):
    """A parameter passed by name, and the argument a call that leaves it
    out takes."""

    default: Default


class Call(ABC):
    """A call of a list function, as the function's `build` sees it: the
    call's span and context K, and its arguments, each built when the
    function asks for it, in the scoping its parameter declares. A function
    asks for each argument the call gives exactly once."""

    @property
    @abstractmethod
    def span(self) -> Span: ...

    @property
    @abstractmethod
    def context(self) -> Cardinality: ...

    @abstractmethod
    def uses_default_argument(self, name: str) -> bool:
        """Whether the call leaves out the argument for `name`, so that it
        takes the parameter's default."""

    @abstractmethod
    def argument(self, name: str) -> lqp.LQPNode:
        """The LQP of a `VALUE` argument."""

    @abstractmethod
    def apply_argument(
        self,
        name: str,
        to: lqp.LQPNode,
        *,
        it: lqp.LQPNode | None = None,
    ) -> lqp.ProjectionNode:
        """The projection of a `FUNCTION` argument applied to each element of
        `to`, whose fields are in scope by name; its binder, or `it`, names
        the element. Given `it`, a node whose cardinality starts with `to`'s,
        the argument binds `it`, or its binder's name, to it instead of the
        element, and its elements' fields are in scope by name, as
        lists when `it` is longer than `to`; `*` expands them (`group`'s
        `into:`, applied to the key)."""

    @abstractmethod
    def set_span(self, node: lqp.LQPNode, span: Span) -> None:
        """Shows `node`, which the function built, as coming from `span` of
        the query. A node the function built and leaves without a span
        shows the call's."""

    @abstractmethod
    def function_span(self, name: str, field: str) -> Span:
        """The span of the field of the `FUNCTION` argument `name`, already
        applied, that produced its output field `field`."""


@dataclass(frozen=True)
class ListFunction(ABC):
    """A function that takes its input whole at its enclosing context K. Each
    subclass is one way the planner and executor handle such a function, and
    declares the parameters all its instances share: positional ones, passed
    by position only, then named ones.

    `build` types a call and builds its LQP node. It asks the call for each
    argument when it needs it, so it decides the order of its checks."""

    name: str

    positional_parameters: ClassVar[tuple[Parameter, ...]]
    named_parameters: ClassVar[tuple[NamedParameter, ...]] = ()

    @abstractmethod
    def build(self, call: Call) -> lqp.LQPNode: ...


@dataclass(frozen=True)
class AggregateFunction(ListFunction, Aggregate):
    """An aggregate called as a list function: it folds the first axis of
    its operand past K into one value per row of K. The aggregates differ only
    in their kernel (`Aggregate`); the planner and executor handle all of
    them with the same code."""

    positional_parameters = (Parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """
        An aggregate's result is at its context K: the cardinality of the
        innermost enclosing projection, value projection, filter predicate, or
        `group` `by:` or `into:` struct (`()` at top level). Its operand starts with K, and
        it folds the first axis of the operand past K. Only an aggregate that
        accepts lists (`count`) takes an operand with more axes.

        - top level, `count(courses.lectures)`: `(C, L)` → `()`, counts the courses
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(C, S)` → `(C,)`
        - error: `sum(courses.lectures.week)`, each element is a list of weeks
        - error: `sum(sum(students.cohort))`, the inner sum is already `()`
        """
        # Fold the operand's first axis past the enclosing context.
        operand = call.argument("operand")
        operand_type = operand.output_type
        cardinality = call.context
        if len(operand_type.cardinality) <= len(cardinality):
            if isinstance(operand_type.element, DynamicType):
                raise AnnotationError(
                    f"aggregate '{self.name}' operand is one dynamic value, not a list;"
                    " a cast to a list makes it one",
                    call.span,
                )
            raise AnnotationError(
                f"aggregate '{self.name}' operand has nothing to fold"
                " beneath the enclosing context",
                call.span,
            )

        # Type one element through the function.
        element_type = self.resolve(operand_type.element)
        if element_type is None:
            if isinstance(operand_type.element, DynamicType):
                raise AnnotationError(
                    f"aggregate '{self.name}' takes no dynamic elements; cast them first",
                    call.span,
                )
            raise AnnotationError(
                f"aggregate '{self.name}' not supported for this type",
                call.span,
            )
        elements_are_lists = len(operand_type.cardinality) > len(cardinality) + 1
        if elements_are_lists and not self.accepts_lists:
            raise AnnotationError(
                f"aggregate '{self.name}' takes scalar elements, but each element here"
                f" is a list; flatten first: {self.name}(flatten(...))",
                call.span,
            )
        # Only an aggregate that accepts optional elements takes them: `count`
        # counts them.
        if optional_from(operand_type, len(cardinality) + 1) and not self.accepts_optional_elements:
            raise AnnotationError(
                f"aggregate '{self.name}' takes elements that are not optional", call.span
            )

        # Of an optional list, the result is null where the list is.
        def fold(present: lqp.LQPNode) -> lqp.LQPNode:
            return lqp.AggregateNode(
                output_type=NqlType(element_type, cardinality, optional=self.optional_result),
                function=self,
                operand=present,
            )

        return skipping_null(operand, len(cardinality), fold)


@dataclass(frozen=True)
class GroupFunction(ListFunction):
    """Partitions the immediate elements of its input by a key, `group`."""

    positional_parameters = (Parameter("input"),)
    named_parameters = (
        NamedParameter("by", Default.ALL_FIELDS, scoping=Scoping.FUNCTION, example="{status}"),
        NamedParameter(
            "into", Default.IT_AS_VALUE, scoping=Scoping.FUNCTION, example="{n: count(it)}"
        ),
    )

    def build(self, call: Call) -> lqp.LQPNode:
        """`group(x, by: {k1, k2})`. The `by:` struct is the key: it
        is evaluated per element of `x` like the struct of `x.{...}`, and
        elements with equal keys form a group. Each output row is the key's
        fields spliced next to `value`. Without `by:` the key is the whole
        element, as with `by: {*}`: `group` finds distinct elements and
        `value` holds each one's occurrences.

        `group` groups the immediate elements of `x`, once per row of the
        enclosing context K, so `x` has exactly one axis past K. At top level
        `group(courses.lectures, by: {week})` is an error, since each element
        is one course's list of lectures: `group(flatten(courses.lectures),
        by: {week})` groups all lectures by week, and inside `courses.{...}`,
        `group(lectures, by: {week})` groups each course's.

        `value` rows are the elements without the fields the key carries:
        an element field is dropped when `by:` has a field of that name
        (docs/query-language.md, Group).

        `into: {...}` builds each group's fields in place of `value`: it is
        evaluated once per group, with the key fields in scope and kept
        before its own, `it` the group's elements, and the elements' fields
        in scope as lists (docs/scope.md)."""
        input_lqp = call.argument("input")
        input_type = input_lqp.output_type
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("group requires a struct", call.span)
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(call.context):
            raise AnnotationError(singleton_message("group", call.context), call.span)
        if len(input_cardinality) > len(call.context) + 1:
            raise AnnotationError(
                "group takes struct elements, but each element here is a list;"
                " flatten first: group(flatten(...), ...)",
                call.span,
            )
        if input_type.optional:
            raise UnsupportedError(
                "group of a list with optional elements is not supported yet", call.span
            )
        # Of an optional list, the result is null where the list is.
        return skipping_null(
            input_lqp, len(call.context), lambda present: self._group(call, present)
        )

    def _group(self, call: Call, input_lqp: lqp.LQPNode) -> lqp.LQPNode:
        """`group` of `input_lqp`, a list per row of the enclosing context K
        whose elements are present structs."""
        input_struct = struct_element(input_lqp.output_type)

        # Evaluate the key per element.
        key_lqp = call.apply_argument("by", to=input_lqp)
        key_struct = struct_element(key_lqp.output_type)

        # A key cannot be named `value`, whether written out or expanded by `*`.
        if key_struct.has_field("value"):
            raise AnnotationError(
                "group key 'value' conflicts with group value field",
                call.function_span("by", "value"),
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
                    call.function_span("by", name),
                )

        # The group node keeps the key whole, next to `value`, whose rows drop
        # the fields the key carries.
        key_names = {key_field.name for key_field in key_struct.fields}
        value_type = NqlType(
            StructType(fields=tuple(f for f in input_struct.fields if f.name not in key_names)),
            cardinality=(Axis(Alignment(Minted.VALUE), optional=False),),
            optional=False,
        )
        # The groups partition the input's elements, once per row of the
        # context.
        output_cardinality = (*call.context, Axis(Alignment(Minted.GROUPS), optional=False))
        group_struct = StructType(
            fields=(
                FieldDef(name="key", field_type=NqlType(key_struct, optional=False)),
                FieldDef(name="value", field_type=value_type),
            )
        )
        group_lqp = lqp.GroupByNode(
            output_type=NqlType(group_struct, cardinality=output_cardinality, optional=False),
            input=input_lqp,
            key=key_lqp,
        )
        group_key_lqp = lqp.FieldAccessNode(
            output_type=effective_field_type(
                NqlType(key_struct, optional=False), group_lqp.output_type
            ),
            producer=group_lqp,
            field_name="key",
        )
        group_value_lqp = lqp.FieldAccessNode(
            output_type=effective_field_type(value_type, group_lqp.output_type),
            producer=group_lqp,
            field_name="value",
        )

        # Each output row is the key's fields, then `into:`'s.
        key_field_lqps = tuple(
            (
                key_field.name,
                lqp.FieldAccessNode(
                    output_type=effective_field_type(
                        key_field.field_type, group_key_lqp.output_type
                    ),
                    producer=group_key_lqp,
                    field_name=key_field.name,
                ),
            )
            for key_field in key_struct.fields
        )
        for key_name, key_access in key_field_lqps:
            call.set_span(key_access, call.function_span("by", key_name))

        # A left-out `into:` is `{value: it}`: the group's elements.
        if call.uses_default_argument("into"):
            into_struct = StructType(fields=(FieldDef(name="value", field_type=value_type),))
            into_field_lqps: tuple[tuple[str, lqp.LQPNode], ...] = (("value", group_value_lqp),)
        else:
            # `into:` is applied to the key, once per group: the key's fields
            # are in scope, `it` is the group's elements, and their fields
            # are lists.
            into_lqp = call.apply_argument("into", to=group_key_lqp, it=group_value_lqp)
            into_struct = struct_element(into_lqp.output_type)
            into_field_lqps = tuple(
                (
                    into_field.name,
                    lqp.FieldAccessNode(
                        output_type=effective_field_type(
                            into_field.field_type, into_lqp.output_type
                        ),
                        producer=into_lqp,
                        field_name=into_field.name,
                    ),
                )
                for into_field in into_struct.fields
            )
            for into_name, into_access in into_field_lqps:
                # The key's fields come first in the output row: `into:`
                # cannot write them again.
                if into_name in key_names:
                    raise AnnotationError(
                        f"duplicate field {into_name!r}",
                        call.function_span("into", into_name),
                    )
                call.set_span(into_access, call.function_span("into", into_name))
        return lqp.ProjectionNode(
            output_type=NqlType(
                StructType(fields=(*key_struct.fields, *into_struct.fields)),
                output_cardinality,
                optional=False,
            ),
            fields=(*key_field_lqps, *into_field_lqps),
            input=group_lqp,
        )


@dataclass(frozen=True)
class FlattenFunction(ListFunction):
    """Concatenates every axis of its input past K into one list, `flatten`."""

    positional_parameters = (Parameter("input"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`flatten(x)` concatenates every axis of `x` past the enclosing
        context K into one list, with a fresh alignment, once per row of K.
        `x` needs at least two axes past K: with one it is already a list per
        row of K, and there is nothing to flatten.

        - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` → `(F,)`
        - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` → `(D, F)`
        - error: `flatten(students)`, one axis past K
        """
        input_lqp = call.argument("input")
        input_type = input_lqp.output_type
        context = call.context
        if len(input_type.cardinality) - len(context) < 2:
            raise AnnotationError(
                "flatten input has nothing to flatten beneath the enclosing context;"
                " it needs a nested list",
                call.span,
            )

        # Of an optional list, the result is null where the list is; a null
        # inner list adds no elements.
        def concatenate(present: lqp.LQPNode) -> lqp.LQPNode:
            return lqp.FlattenNode(
                # Concatenating keeps the elements as they are.
                output_type=NqlType(
                    input_type.element,
                    (*context, Axis(Alignment(Minted.ROWS), optional=False)),
                    optional=input_type.optional,
                ),
                input=present,
            )

        return skipping_null(input_lqp, len(context), concatenate)


@dataclass(frozen=True)
class HasValueFunction(ListFunction):
    """`has_value(x)`: whether `x` is present."""

    positional_parameters = (Parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`has_value(x)` tests `x` once per row of the enclosing context K,
        and does not lift over a list: for `ys: list(int)?`, `has_value(ys)`
        is one bool."""
        operand = call.argument("operand")
        if not optional_at(operand.output_type, len(call.context)):
            raise AnnotationError("has_value needs an optional value", call.span)
        return lqp.HasValueNode(
            output_type=NqlType(BoolType(), call.context, optional=False),
            operand=operand,
        )


@dataclass(frozen=True)
class EntriesFunction(ListFunction):
    """`entries(x)`: the fields of a dynamic object as a list."""

    positional_parameters = (Parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`entries(x)`, for a dynamic `x`, is per element of `x` the list
        of its fields, `{key: text, value: dynamic?}` in order, with a
        fresh alignment; null where the element is not an object. It is how
        an object used as a map, whose keys a query cannot name, is read."""
        operand = call.argument("operand")
        operand_type = operand.output_type
        if not isinstance(operand_type.element, DynamicType):
            raise AnnotationError("entries takes a dynamic value", call.span)
        entry = StructType(
            fields=(
                FieldDef(name="key", field_type=NqlType(TextType(), optional=False)),
                FieldDef(name="value", field_type=NqlType(DynamicType(), optional=True)),
            )
        )
        return lqp.DynamicEntriesNode(
            output_type=NqlType(
                entry,
                (*operand_type.cardinality, Axis(Alignment(Minted.ENTRIES), optional=True)),
                optional=False,
            ),
            operand=operand,
        )
