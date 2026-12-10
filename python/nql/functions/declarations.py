"""The declarations of list functions: their parameters, and how each is
typed and builds its LQP node. The LQP builder types a call through them;
what a node holds for the executor is in `nql.functions.kernels`."""

from abc import ABC, abstractmethod
from dataclasses import dataclass, field
from enum import Enum
from typing import ClassVar

from nql.errors import AnnotationError, UnsupportedError, singleton_message
from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    AggregateSignature,
    sort_key,
    struct_sort_key,
)
from nql.functions.signatures import (
    Signature,
    bind_signatures,
    check_signatures,
    matching_signature,
)
from nql.planner import lqp
from nql.span import Span
from nql.types.alignments import with_fresh_first_lists
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted, same_cardinality
from nql.types.catalog import TypeCatalog
from nql.types.element import BOOL, ElementType, FieldDef, PrimitiveType, StructType
from nql.types.type import (
    NqlType,
    effective_field_type,
    is_optional_at,
    is_optional_from,
    relative_field_type,
    struct_element,
)


class Default(Enum):
    """An argument the LQP builder supplies when a call leaves out a
    parameter."""

    # The whole element, the `{*}` struct: group's `by:` key.
    ALL_FIELDS = "all_fields"
    # The applied-to list as `value`, the `{value: it}` struct: group's `into:`.
    IT_AS_VALUE = "it_as_value"
    # The element itself, `it`: prefix's `of:`, and sort's `by:`, which sort
    # lowers itself to the element.
    ELEMENT = "element"


class Scoping(Enum):
    """Where a parameter's argument is evaluated. A function asks for each
    argument through the `Call` method of its scoping, and the builder
    checks the two agree."""

    # In the call's own scope: one value per row of the call's context K.
    VALUE = "value"
    # A function of an element, which the callee applies to each element of
    # a list it names, like the struct of a projection over that list.
    FUNCTION = "function"
    # Any expression, evaluated once per element of a list the callee names,
    # like the body of a value projection over that list: sort's `by:`, a
    # struct, and prefix's `of:`.
    ELEMENT = "element"


@dataclass(frozen=True)
class Parameter:
    """A parameter, and where its argument is evaluated. A `FUNCTION`
    argument is a struct, and so is an `ELEMENT` argument with an `example`;
    the `example` is shown when it is not."""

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

    @property
    @abstractmethod
    def type_catalog(self) -> TypeCatalog:
        """The type catalog the query is built with, which orders each
        primitive's values."""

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
    def apply_expression(self, name: str, to: lqp.LQPNode) -> lqp.LQPNode:
        """The LQP of an `ELEMENT` argument evaluated once per immediate
        element of `to`, one axis past K, in the scope the body of `to.(...)`
        would have: the element's fields are in scope by name, and `it` is
        the element, a list when `to` has more axes. Its cardinality starts
        with `to`'s up to that axis."""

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
    its operand past K into one value per row of K, which may be a list
    (`single`). The aggregates differ only
    in their kernel (`Aggregate`): the planner and executor handle all of
    them with the same code. Each subclass is one way of finding the
    signature for an element."""

    positional_parameters = (Parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """
        An aggregate's result is at its context K: the cardinality of the
        innermost enclosing projection, value projection, filter predicate, or
        `group` `by:` or `into:` struct (`()` at top level). Its operand starts with K, and
        it folds the first axis of the operand past K. The function's
        `signature_for` gives its signature for one element: only `count` and
        `single` take elements that are lists, and only `single` gives a list,
        whose axes follow K.

        - top level, `count(courses.lectures)`: `(C, L)` → `()`, counts the courses
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(C, S)` → `(C,)`
        - error: `sum(courses.lectures.week)`, each element is a list of weeks
        - error: `sum(sum(students.cohort))`, the inner sum is already `()`
        - `single(courses.lectures)`: `(C, L)` → `(L',)`, L' fresh
        """
        # Fold the operand's first axis past the enclosing context.
        operand = call.argument("operand")
        operand_type = operand.output_type
        cardinality = call.context
        if len(operand_type.cardinality) <= len(cardinality):
            raise AnnotationError(
                f"aggregate '{self.name}' operand has nothing to fold"
                " beneath the enclosing context",
                call.span,
            )

        # An aggregate of an optional list is not supported yet.
        if is_optional_at(operand_type, len(cardinality)):
            raise UnsupportedError(
                f"aggregate '{self.name}' of an optional list is not supported yet", call.span
            )

        # The type of one element of the folded list, relative to it.
        element = relative_field_type(
            operand_type, operand_type.cardinality[: len(cardinality) + 1]
        )

        # The aggregate's signature for that element folds the operand.
        match self.signature_for(element):
            case AggregateSignature(result=result) as signature:
                # The result's first lists leave the rows of the folded list
                # they were in, so they get fresh alignments
                # (docs/implementation/alignments.md); a result that is a list keeps
                # its axes after K.
                output_per_row = with_fresh_first_lists(result, Minted.PICKED)
                return lqp.AggregateNode(
                    output_type=NqlType(
                        output_per_row.element,
                        (*cardinality, *output_per_row.cardinality),
                        optional=output_per_row.optional,
                    ),
                    signature=signature,
                    operand=operand,
                )
            case str(message):
                raise AnnotationError(message, call.span)


@dataclass(frozen=True)
class ScalarAggregateFunction(AggregateFunction):
    """An aggregate declared by signatures: it takes a list of scalar
    elements that are not optional, and each signature declares one element
    type it takes. `optional_result` says whether the result may be null
    (`min` of an empty list)."""

    signatures: tuple[Signature[Aggregate, AggregateApply], ...]
    optional_result: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, 1)
        bind_signatures(self, self.signatures)

    def signature_for(self, element: NqlType) -> AggregateSignature | str:
        declared = matching_signature(self.signatures, (element.element,))
        if declared is None:
            return f"aggregate '{self.name}' not supported for this type"
        if element.cardinality:
            return (
                f"aggregate '{self.name}' takes a list of scalar elements, but each element here"
                f" is a list; flatten first: {self.name}(flatten(...))"
            )
        if element.optional:
            return f"aggregate '{self.name}' takes a list of elements that are not optional"
        return AggregateSignature(
            declared_by=self,
            element=element,
            result=NqlType(declared.result, optional=self.optional_result),
            apply=declared.apply,
        )


@dataclass(frozen=True)
class CountFunction(AggregateFunction):
    """`count`, which counts any elements, lists, structs and null ones
    included: its signature for an element takes that element and gives
    `result`, which is never null."""

    result: PrimitiveType
    apply: AggregateApply

    def signature_for(self, element: NqlType) -> AggregateSignature | str:
        return AggregateSignature(
            declared_by=self,
            element=element,
            result=NqlType(self.result, optional=False),
            apply=self.apply,
        )


@dataclass(frozen=True)
class SingleFunction(AggregateFunction):
    """`single`, which gives its one element, whatever it is, a list
    included: its signature for an element takes that element and gives
    it."""

    apply: AggregateApply

    def signature_for(self, element: NqlType) -> AggregateSignature | str:
        return AggregateSignature(
            declared_by=self, element=element, result=element, apply=self.apply
        )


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
        (docs/language/group.md).

        `into: {...}` builds each group's fields in place of `value`: it is
        evaluated once per group, with the key fields in scope and kept
        before its own, `it` the group's elements, and the elements' fields
        in scope as lists (docs/language/group.md)."""
        input_lqp = call.argument("input")
        input_type = input_lqp.output_type
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("group requires a struct", call.span)
        input_struct = input_type.element
        input_cardinality = input_type.cardinality
        if len(input_cardinality) <= len(call.context):
            raise AnnotationError(singleton_message("group", call.context), call.span)
        if len(input_cardinality) > len(call.context) + 1:
            raise AnnotationError(
                "group takes struct elements, but each element here is a list;"
                " flatten first: group(flatten(...), ...)",
                call.span,
            )
        if is_optional_from(input_type, len(call.context)):
            raise UnsupportedError(
                "group of an optional list or optional elements is not supported yet", call.span
            )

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
        # An optional list is not supported yet; a null inner list adds no
        # elements.
        if is_optional_at(input_type, len(context)):
            raise UnsupportedError("flatten of an optional list is not supported yet", call.span)
        return lqp.FlattenNode(
            # Concatenating keeps the elements as they are.
            output_type=NqlType(
                input_type.element,
                (*context, Axis(Alignment(Minted.ROWS), optional=False)),
                optional=input_type.optional,
            ),
            input=input_lqp,
        )


@dataclass(frozen=True)
class HasValueFunction(ListFunction):
    """`has_value(x)`: whether `x` is present."""

    positional_parameters = (Parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`has_value(x)` tests `x` once per row of the enclosing context K,
        and does not lift over a list: for `ys: list(int)?`, `has_value(ys)`
        is one bool."""
        operand = call.argument("operand")
        if not is_optional_at(operand.output_type, len(call.context)):
            raise AnnotationError("has_value needs an optional value", call.span)
        return lqp.HasValueNode(
            output_type=NqlType(BOOL, call.context, optional=False),
            operand=operand,
        )


def orderability_problem(element: ElementType) -> str | None:
    """Why values of `element` have no ordering, or None when they do: the
    primitives, and structs whose fields are all orderable values. A list is
    not orderable."""
    match element:
        case PrimitiveType():
            return None
        case StructType(fields=fields):
            for field_def in fields:
                if field_def.field_type.cardinality:
                    return f"field {field_def.name!r} is a list"
                if (problem := orderability_problem(field_def.field_type.element)) is not None:
                    return f"field {field_def.name!r}: {problem}"
            return None


def _check_one_axis_past_context(name: str, input_type: NqlType, call: Call) -> None:
    """`name`'s input has exactly one axis past the context K, like `group`'s:
    its immediate elements are not lists, and neither the list nor its
    elements are optional (not supported yet)."""
    if len(input_type.cardinality) <= len(call.context):
        raise AnnotationError(singleton_message(name, call.context), call.span)
    if len(input_type.cardinality) > len(call.context) + 1:
        raise AnnotationError(
            f"{name} takes elements that are not lists, but each element here is a list;"
            f" flatten first: {name}(flatten(...), ...)",
            call.span,
        )
    if is_optional_from(input_type, len(call.context)):
        raise UnsupportedError(
            f"{name} of an optional list or optional elements is not supported yet", call.span
        )


@dataclass(frozen=True)
class SortFunction(ListFunction):
    """Reorders the immediate elements of its input by a key, `sort`."""

    positional_parameters = (Parameter("input"),)
    named_parameters = (
        NamedParameter("by", Default.ELEMENT, scoping=Scoping.ELEMENT, example="{amount}"),
    )

    def build(self, call: Call) -> lqp.LQPNode:
        """`sort(x, by: {k1, k2})` reorders the immediate elements of `x`,
        once per row of the enclosing context K, stably. The `by:` struct is
        the key: it is evaluated once per immediate element of `x`, like the
        body of `x.(...)`, with the element's fields in scope and `it` the
        element, a list when `x` has more axes. The elements are ordered by
        its fields in order. Each field is a list over `x`'s elements,
        ascending unless `desc` marked it: `by: {account, a: desc(amount)}`.
        Without `by:` the key is the element, in the direction of `x`'s
        list: `sort(desc(xs))`. An element that is a list moves whole, and
        needs a `by:`, since a list is not orderable.

        - top level, `sort(transactions, by: {ts})`: `(T,)` → `(S,)`
        - `courses.{l: sort(lectures, by: {w: desc(week)})}`: K = `(C,)`,
          `(C, L)` → `(C, S)`
        - `sort(degrees.years, by: {n: count(it)})`: `(D, Y)` → `(S, Y)`
        - error: `sort(degrees.years, by: {year})`, a key per year, not per
          list
        """
        input_lqp = call.argument("input")
        input_type = input_lqp.output_type
        context_depth = len(call.context)
        if len(input_type.cardinality) <= context_depth:
            raise AnnotationError(singleton_message("sort", call.context), call.span)
        if any(axis.optional for axis in input_type.cardinality[context_depth:]):
            raise UnsupportedError(
                "sort of an optional list or a list of optional lists is not supported yet",
                call.span,
            )
        input_axis = input_type.cardinality[context_depth]

        # The key: the element, or the `by:` struct, each field in the
        # direction of its list.
        key_lqp: lqp.LQPNode
        if call.uses_default_argument("by"):
            key_lqp = input_lqp
            if len(input_type.cardinality) > context_depth + 1:
                raise AnnotationError(
                    "sort key is not orderable: each element is a list", call.span
                )
            if (problem := orderability_problem(input_type.element)) is not None:
                raise AnnotationError(f"sort key is not orderable: {problem}", call.span)
            key = sort_key(input_type.element, call.type_catalog, descending=input_axis.descending)
        else:
            key_lqp = call.apply_expression("by", to=input_lqp)
            element_cardinality = input_type.cardinality[: context_depth + 1]
            if not same_cardinality(key_lqp.output_type.cardinality, element_cardinality):
                raise AnnotationError("sort 'by:' must be one value per element", call.span)
            assert isinstance(key_lqp, lqp.ProjectionNode)
            key_struct = struct_element(key_lqp.output_type)
            if (problem := orderability_problem(key_struct)) is not None:
                raise AnnotationError(f"sort key is not orderable: {problem}", call.span)
            field_elements = {field.name: field.field_type.element for field in key_struct.fields}
            key = struct_sort_key(
                tuple(
                    (
                        name,
                        sort_key(
                            field_elements[name],
                            call.type_catalog,
                            descending=field_lqp.output_type.cardinality[context_depth].descending,
                        ),
                    )
                    for name, field_lqp in key_lqp.fields
                )
            )

        # The sorted list takes a fresh alignment and keeps the input's
        # direction; the axes inside each element are kept.
        return lqp.SortNode(
            output_type=NqlType(
                input_type.element,
                (
                    *call.context,
                    Axis(
                        Alignment(Minted.ROWS),
                        optional=False,
                        descending=input_axis.descending,
                    ),
                    *input_type.cardinality[context_depth + 1 :],
                ),
                optional=input_type.optional,
            ),
            input=input_lqp,
            key=key_lqp,
            sort_key=key,
        )


@dataclass(frozen=True)
class PrefixFunction(ListFunction):
    """Builds fields for each element from the elements up to it, `prefix`.
    Deferred: the owner settles `sort` first."""

    positional_parameters = (Parameter("input"),)
    named_parameters = (
        NamedParameter("of", Default.ELEMENT, scoping=Scoping.ELEMENT),
        NamedParameter(
            "into", Default.IT_AS_VALUE, scoping=Scoping.FUNCTION, example="{total: sum(it)}"
        ),
    )

    def build(self, call: Call) -> lqp.LQPNode:
        """`prefix(x, of: v, into: {...})` gives each immediate element of
        `x` its fields, then `into:`'s. `of:` is evaluated per element, one
        value each. `into:` is applied to each element, with the element's
        fields in scope and `it` the list of `of:` values from the first
        element up to and including this one. The result keeps `x`'s
        alignment: one row per element, in order."""
        input_lqp = call.argument("input")
        input_type = input_lqp.output_type
        if not isinstance(input_type.element, StructType):
            raise AnnotationError("prefix requires a struct", call.span)
        input_struct = input_type.element
        _check_one_axis_past_context("prefix", input_type, call)
        of_lqp = call.apply_expression("of", to=input_lqp)
        element_cardinality = input_type.cardinality[: len(call.context) + 1]
        if not same_cardinality(of_lqp.output_type.cardinality, element_cardinality):
            raise AnnotationError("prefix 'of:' must be one value per element", call.span)
        of_type = of_lqp.output_type
        prefix_lqp = lqp.PrefixNode(
            output_type=NqlType(
                of_type.element,
                (*of_type.cardinality, Axis(Alignment(Minted.ROWS), optional=False)),
                optional=of_type.optional,
            ),
            input=of_lqp,
        )
        into_lqp = call.apply_argument("into", to=input_lqp, it=prefix_lqp)
        into_struct = struct_element(into_lqp.output_type)
        element_field_lqps = tuple(
            (
                element_field.name,
                lqp.FieldAccessNode(
                    output_type=effective_field_type(element_field.field_type, input_type),
                    producer=input_lqp,
                    field_name=element_field.name,
                ),
            )
            for element_field in input_struct.fields
        )
        into_field_lqps: list[tuple[str, lqp.LQPNode]] = []
        for into_field in into_struct.fields:
            if input_struct.has_field(into_field.name):
                raise AnnotationError(
                    f"duplicate field {into_field.name!r}",
                    call.function_span("into", into_field.name),
                )
            into_access = lqp.FieldAccessNode(
                output_type=effective_field_type(into_field.field_type, into_lqp.output_type),
                producer=into_lqp,
                field_name=into_field.name,
            )
            call.set_span(into_access, call.function_span("into", into_field.name))
            into_field_lqps.append((into_field.name, into_access))
        return lqp.ProjectionNode(
            output_type=NqlType(
                StructType(fields=(*input_struct.fields, *into_struct.fields)),
                input_type.cardinality,
                optional=False,
            ),
            fields=(*element_field_lqps, *into_field_lqps),
            input=input_lqp,
        )


@dataclass(frozen=True)
class DirectionFunction(ListFunction):
    """`desc(xs)` or `asc(xs)`: the list `xs`, marked to be sorted
    descending or ascending. Either sets the direction, whatever it was:
    `asc(desc(xs))` is ascending."""

    descending: bool = field(kw_only=True)
    positional_parameters = (Parameter("list"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`desc(xs)` gives `xs` unchanged, its list marked descending
        (`Axis.descending`), for `sort` to read; `asc(xs)` marks it
        ascending. `xs` is a list of orderable
        values: at top level `desc(transactions.amount)`; inside a
        projection, a field of the projected list, which is one value per
        row there and a list over the projection's rows, as in
        `by: {a: desc(amount)}`. Its immediate elements are not lists: at
        top level, `desc(courses.lectures.week)` is an error. `desc(1)` is
        an error: `1` is not a list. The mark is on the last axis."""
        list_lqp = call.argument("list")
        list_type = list_lqp.output_type
        cardinality = list_type.cardinality
        if not cardinality:
            raise AnnotationError(f"{self.name} takes a list, but this is one value", call.span)
        if len(cardinality) > len(call.context) + 1:
            raise AnnotationError(
                f"{self.name} takes a list of values that are not lists,"
                " but each element here is a list",
                call.span,
            )
        if (problem := orderability_problem(list_type.element)) is not None:
            message = f"{self.name} of values that are not orderable: {problem}"
            raise AnnotationError(message, call.span)
        last = cardinality[-1]
        return lqp.DirectionNode(
            output_type=NqlType(
                list_type.element,
                (
                    *cardinality[:-1],
                    Axis(last.alignment, optional=last.optional, descending=self.descending),
                ),
                optional=list_type.optional,
            ),
            input=list_lqp,
            descending=self.descending,
        )
