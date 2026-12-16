"""The declarations of the functions a query calls: list functions, with
their parameters, and scalar functions, the operators among them; and how
each call is typed and builds its LQP node. The LQP builder types a call
through them; what a node holds for the executor is in
`nql.functions.kernels`."""

from abc import ABC, abstractmethod
from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import Enum, auto
from typing import Any, ClassVar

from nql.errors import AnnotationError, UnsupportedError, singleton_message
from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    AggregateSignature,
    ScalarOp,
)
from nql.functions.signatures import (
    Default,
    NoSignature,
    Parameter,
    PassedBy,
    Signature,
    SignatureChoice,
    bind_signatures,
    check_signatures,
    choose_signature,
)
from nql.planner import lqp
from nql.span import Span
from nql.types.alignments import with_fresh_first_lists
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted, same_cardinality
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import BOOL, FieldDef, PrimitiveType, StructType
from nql.types.type import (
    NqlType,
    cardinality_of,
    effective_field_type,
    element_kind,
    element_of,
    is_optional_at,
    is_optional_from,
    outermost_optional_depth,
    strip,
    struct_element,
    wrap,
)


@dataclass(frozen=True)
class Argument:
    """An argument of a call built in the call's scope (`Call.argument`): its
    LQP, and its source span, the argument as the query writes it."""

    lqp: lqp.LQPNode
    span: Span


class Callee(Enum):
    """How a query writes the function it calls."""

    OPERATOR = auto()  # `a + b`, `-a`, `t?`
    FUNCTION = auto()  # `list(t)`, by name with its arguments in parentheses


class Call(ABC):
    """A call of a function, as the function's `build` sees it: the
    call's span and context K, the type catalog, how the query writes the
    callee, and its arguments, each built when the function asks for it. A
    function asks for each argument the call gives exactly once."""

    @property
    @abstractmethod
    def span(self) -> Span: ...

    @property
    @abstractmethod
    def callee(self) -> Callee: ...

    @property
    @abstractmethod
    def context(self) -> Cardinality: ...

    @property
    @abstractmethod
    def type_catalog(self) -> TypeCatalog:
        """The type catalog, whose implicit conversions a function chooses
        its signature with."""

    @property
    @abstractmethod
    def parameters(self) -> tuple[Parameter[None], ...]:
        """The parameters the call binds: the entry of the function's
        `signatures_parameters` for the number of arguments the call gives
        by position."""

    @abstractmethod
    def uses_default_argument(self, name: str) -> bool:
        """Whether the call leaves out the argument for `name`, so that it
        takes the parameter's default."""

    @abstractmethod
    def argument(self, name: str) -> Argument:
        """The argument the call gives for parameter `name`, built in the
        call's scope: its LQP and where the query writes it."""

    @abstractmethod
    def lift(self, producer: lqp.LQPNode, donor: lqp.LQPNode, span: Span) -> lqp.LQPNode:
        """`producer` lifted to `donor` when it is shorter: it is one value
        per row of the context, so it is zipped with all its axes; the lift's
        source is `span`. Otherwise `producer` itself."""

    @abstractmethod
    def cast(self, operand: lqp.LQPNode, conversion: Conversion, span: Span) -> lqp.CastNode:
        """`operand` converted by `conversion`, a cast whose source is
        `span`; a function casts an argument whose signature takes it
        converted."""

    @abstractmethod
    def apply_argument(
        self,
        name: str,
        to: lqp.LQPNode,
        *,
        it: lqp.LQPNode | None = None,
    ) -> lqp.LQPNode:
        """The struct of argument `name`, built once per element of `to`,
        whose fields are in scope by name; its binder, or `it`, names the
        element. Its cardinality is `to`'s: every field is lifted to `to`,
        so `by: {a: 42}` gives one `{a: 42}` per element of `to`, and
        `by: {}` one `{}`. Given `it`, a node whose cardinality starts with
        `to`'s, the argument binds `it`, or its binder's name, to it instead
        of the element, and its elements' fields are in scope by name, as
        lists when `it` is longer than `to`; `*` expands them (`group`'s
        `into:`, applied to the key). An argument that is not a struct is an
        error that shows the parameter's `example`, a struct that would do.
        The struct shows as coming from the struct, and `it`, when it has
        no span yet, from its first read in the struct or else the struct.
        When the call leaves the argument out, the function applies its
        default, `{*}`; `group` handles a left-out `into:` itself."""

    @abstractmethod
    def set_span(self, node: lqp.LQPNode, span: Span) -> None:
        """Shows `node`, which the function built, as coming from `span` of
        the query. A function gives a span to each node it builds other
        than its result, which shows the call's."""

    @abstractmethod
    def function_span(self, name: str, field: str) -> Span:
        """The span of the field of the argument `name`, already applied to
        each element of a list, that produced its output field `field`."""


@dataclass(frozen=True)
class Function(ABC):
    """A function a query calls, by its name or, for an operator, by its
    symbol or keyword (`+`, `and`). Each subclass is one way the planner and
    executor handle a function.

    `build` types a call and builds its LQP node. It asks the call for each
    argument when it needs it, so it decides the order of its checks, and
    whether it asks for an argument built in the call's scope (`argument`) or
    one applied to each element of a list (`apply_argument`)."""

    name: str

    @abstractmethod
    def signatures_parameters(self) -> Mapping[int, tuple[Parameter[None], ...]]:
        """The parameters a call binds, by the number of arguments it gives
        by position. A scalar function has an entry for each number of
        parameters its signatures have: their names, without their types.
        A list function has one entry, its `parameters`. The key of an entry
        is its number of parameters passed by position, and all entries pass
        the same parameters by name."""

    @abstractmethod
    def build(self, call: Call) -> lqp.LQPNode: ...


def _check_list_function_parameters(parameters: tuple[Parameter[None], ...]) -> None:
    """Asserts that a list function's parameters have unique names, those
    passed by position come before those passed by name, and each passed by
    name has a default, which a call that leaves it out takes."""
    names = tuple(parameter.name for parameter in parameters)
    assert len(set(names)) == len(names), f"parameter names {names} repeat a name"

    # Those passed by position come first.
    positional = tuple(p for p in parameters if p.passed_by is PassedBy.POSITION)
    named = tuple(p for p in parameters if p.passed_by is PassedBy.NAME)
    if parameters != (*positional, *named):
        after_named = parameters[parameters.index(named[0]) :]
        late = next(p for p in after_named if p.passed_by is PassedBy.POSITION)
        raise AssertionError(
            f"parameter {late.name!r} is passed by position after one passed by name"
        )

    # Each passed by name has a default.
    for parameter in named:
        assert parameter.default is not None, (
            f"parameter {parameter.name!r} is passed by name and has no default"
        )


def positional_parameter(name: str) -> Parameter[None]:
    """A parameter passed by position, with no type."""
    return Parameter(name=name, type=None, passed_by=PassedBy.POSITION, default=None, example=None)


def named_parameter(name: str, default: Default, example: str) -> Parameter[None]:
    """A list function's parameter passed by name, which takes `default` when
    a call leaves it out; `example` is an argument that would do."""
    return Parameter(
        name=name, type=None, passed_by=PassedBy.NAME, default=default, example=example
    )


@dataclass(frozen=True)
class ListFunction(Function):
    """A function that takes its input whole at its enclosing context K: an
    aggregate, `group`, `flatten` or `has_value`. Each subclass declares the
    parameters all its instances share, those passed by position before
    those passed by name."""

    parameters: ClassVar[tuple[Parameter[None], ...]]

    def __init_subclass__(cls, **kwargs: Any) -> None:
        super().__init_subclass__(**kwargs)
        if "parameters" in vars(cls):
            _check_list_function_parameters(cls.parameters)

    def signatures_parameters(self) -> Mapping[int, tuple[Parameter[None], ...]]:
        positional_parameter_count = sum(
            parameter.passed_by is PassedBy.POSITION for parameter in self.parameters
        )
        return {positional_parameter_count: self.parameters}


@dataclass(frozen=True)
class ScalarFunction(Function, ScalarOp):
    """A function applied pointwise to single values, at most one of its
    arguments a list in each row of the context K, lifted as an operator's
    operand is (docs/language/operators.md). The operators other than `??`
    are scalar functions. Its arguments are positional, as many as one of
    its signatures has parameters, one or more; `build` chooses the
    signature by the arguments' element types and builds a `FunctionNode`."""

    def __post_init__(self) -> None:
        super().__post_init__()
        # Signatures with as many parameters name them alike, so a call binds
        # the same parameters whichever of them it ends up with.
        names_by_count: dict[int, tuple[str, ...]] = {}
        for signature in self.signatures:
            names = tuple(parameter.name for parameter in signature.parameters)
            first = names_by_count.setdefault(len(names), names)
            assert first == names, (
                f"{self.name}: signatures with {len(names)} parameter(s) name them differently"
            )

    def signatures_parameters(self) -> Mapping[int, tuple[Parameter[None], ...]]:
        return {
            len(signature.parameters): tuple(
                positional_parameter(parameter.name) for parameter in signature.parameters
            )
            for signature in self.signatures
        }

    def build(self, call: Call) -> lqp.LQPNode:
        arguments = tuple(call.argument(parameter.name) for parameter in call.parameters)
        kinds = tuple(element_kind(argument.lqp.output_type) for argument in arguments)

        # The signature for the arguments' element types. The error texts
        # name the callee as the query writes it.
        match call.callee, arguments:
            case Callee.OPERATOR, (_,):
                what, types = f"unary '{self.name}'", "this type"
            case Callee.OPERATOR, _:
                what, types = f"operator '{self.name}'", "these types"
            case Callee.FUNCTION, (_,):
                what, types = f"function '{self.name}'", "this type"
            case Callee.FUNCTION, _:
                what, types = f"function '{self.name}'", "these types"
        match choose_signature(self.signatures, kinds, call.type_catalog):
            case NoSignature.NONE_FITS:
                raise AnnotationError(f"{what} not supported for {types}", call.span)
            case NoSignature.TIE:
                raise AnnotationError(
                    f"{what} is ambiguous for {types}:"
                    " several signatures need the same number of conversions",
                    call.span,
                )
            case SignatureChoice(signature=signature, conversions=conversions):
                pass

        # Each argument the signature converts is cast first, so one that is
        # lifted below is converted once per row of the context.
        converted = tuple(
            _converted(call, argument, conversion)
            for argument, conversion in zip(arguments, conversions, strict=True)
        )

        # Every argument starts with the context K; those longer than K are lists.
        depth = len(call.context)
        for argument in converted:
            assert same_cardinality(cardinality_of(argument.output_type)[:depth], call.context)
        list_arguments = [
            argument for argument in converted if len(cardinality_of(argument.output_type)) > depth
        ]

        # The other arguments are one value per row of K: pair each with the
        # rows of the list argument. With no list argument nothing is lifted.
        match list_arguments:
            case []:
                lifted = converted
                cardinality = call.context
            case [donor]:
                lifted = tuple(
                    call.lift(argument, donor, original.span)
                    for argument, original in zip(converted, arguments, strict=True)
                )
                cardinality = cardinality_of(donor.output_type)
            case _:
                # Which elements of two lists pair is not decided by their cardinalities.
                raise AnnotationError(
                    f"{what} cannot be applied between two lists;"
                    " write it inside a value projection, e.g. items.(count * price)",
                    call.span,
                )

        return lqp.FunctionNode(
            # A null argument gives null. The lifted arguments share their axes,
            # so only the element can differ.
            output_type=wrap(
                NqlType(
                    signature.result,
                    optional=any(element_of(argument.output_type).optional for argument in lifted),
                ),
                cardinality,
            ),
            signature=signature,
            arguments=lifted,
        )


def _converted(call: Call, argument: Argument, conversion: Conversion | None) -> lqp.LQPNode:
    """`argument` cast by `conversion`, or as it is where its signature takes
    it unconverted; the cast's source is the argument."""
    if conversion is None:
        return argument.lqp
    return call.cast(argument.lqp, conversion, argument.span)


@dataclass(frozen=True)
class AggregateFunction(ListFunction, Aggregate):
    """An aggregate called as a list function: it folds the first axis of
    its operand past K into one value per row of K, which may be a list
    (`single`). The aggregates differ only
    in their kernel (`Aggregate`): the planner and executor handle all of
    them with the same code. Each subclass is one way of finding the
    signature for an element."""

    parameters = (positional_parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """
        An aggregate's result is at its context K: the cardinality of the
        innermost enclosing projection, value projection, filter predicate, or
        `group` `by:` or `into:` struct (`()` at top level). Its operand starts with K, and
        it folds the first axis of the operand past K. The function's
        `signature_for` gives its signature for one element: only `count` and
        `single` take elements that are lists, and only `single` gives a list,
        whose axes follow K. Where the signature takes the element converted
        (`avg` of ints), the operand gets an implicit cast.

        - top level, `count(courses.lectures)`: `(C, L)` → `()`, counts the courses
        - `courses.{n: count(lectures)}`: K = `(C,)`, `(C, L)` → `(C,)`
        - `courses.{n: count(students)}`: K = `(C,)`, `(C, S)` → `(C,)`
        - error: `sum(courses.lectures.week)`, each element is a list of weeks
        - error: `sum(sum(students.cohort))`, the inner sum is already `()`
        - `single(courses.lectures)`: `(C, L)` → `(L',)`, L' fresh
        """
        # Fold the operand's first axis past the enclosing context.
        argument = call.argument("operand")
        operand = argument.lqp
        operand_type = operand.output_type
        cardinality = call.context
        if len(cardinality_of(operand_type)) <= len(cardinality):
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

        # The type of one element of the folded list.
        element = strip(operand_type, len(cardinality) + 1)

        # The aggregate's signature for that element folds the operand, cast
        # where the signature takes the element converted.
        match self.signature_for(element, call.type_catalog):
            case str(message):
                raise AnnotationError(message, call.span)
            case AggregateSignature() as signature:
                pass
        if element_kind(signature.element) != element_kind(element):
            conversion = call.type_catalog.implicit_conversion(
                element_kind(element), element_kind(signature.element)
            )
            assert conversion is not None, (
                f"no implicit conversion from {element} to {signature.element}"
            )
            operand = call.cast(operand, conversion, argument.span)

        # The result's first lists leave the rows of the folded list they
        # were in, so they get fresh alignments
        # (docs/implementation/alignments.md); a result that is a list keeps
        # its axes after K.
        output_per_row = with_fresh_first_lists(signature.result, Minted.PICKED)
        return lqp.AggregateNode(
            output_type=wrap(output_per_row, cardinality),
            signature=signature,
            operand=operand,
        )


@dataclass(frozen=True)
class ScalarAggregateFunction(AggregateFunction):
    """An aggregate declared by signatures: it takes a list of scalar
    elements that are not optional, and each signature declares one element
    type it takes. `optional_result` says whether the result may be null
    (`min` of an empty list)."""

    signatures: tuple[Signature[Aggregate, AggregateApply], ...]
    optional_result: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, minimum=1, maximum=1)

        # Each signature names its parameters as the aggregate does.
        operand_names = tuple(parameter.name for parameter in self.parameters)
        for signature in self.signatures:
            signature_names = tuple(parameter.name for parameter in signature.parameters)
            assert signature_names == operand_names, (
                f"{self.name}: signature names {signature_names}, not {operand_names}"
            )
        bind_signatures(self, self.signatures)

    def signature_for(
        self, element: NqlType, type_catalog: TypeCatalog
    ) -> AggregateSignature | str:
        # The declared signature for the element type, with the fewest
        # implicit conversions.
        match choose_signature(self.signatures, (element_kind(element),), type_catalog):
            case NoSignature.NONE_FITS:
                return f"aggregate '{self.name}' not supported for this type"
            case NoSignature.TIE:
                return (
                    f"aggregate '{self.name}' is ambiguous for this type:"
                    " several signatures need the same number of conversions"
                )
            case SignatureChoice(signature=declared):
                pass
        # Each element is a scalar that is not optional.
        if cardinality_of(element):
            return (
                f"aggregate '{self.name}' takes a list of scalar elements, but each element here"
                f" is a list; flatten first: {self.name}(flatten(...))"
            )
        if element_of(element).optional:
            return f"aggregate '{self.name}' takes a list of elements that are not optional"
        (parameter,) = declared.parameters
        return AggregateSignature(
            declared_by=self,
            element=NqlType(parameter.type, optional=False),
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

    def signature_for(
        self, element: NqlType, type_catalog: TypeCatalog
    ) -> AggregateSignature | str:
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

    def signature_for(
        self, element: NqlType, type_catalog: TypeCatalog
    ) -> AggregateSignature | str:
        return AggregateSignature(
            declared_by=self, element=element, result=element, apply=self.apply
        )


def projected_value(node: lqp.LQPNode) -> lqp.LQPNode:
    """`node`, or the value a projection step `node` gives, through every
    projection: `x.(it)` gives `x`'s values."""
    match node:
        case lqp.ProjectionNode(value=value):
            return projected_value(value)
        case _:
            return node


@dataclass(frozen=True)
class GroupFunction(ListFunction):
    """Partitions the immediate elements of its input by a key, `group`."""

    parameters = (
        positional_parameter("input"),
        named_parameter("by", Default.ALL_FIELDS, "{status}"),
        named_parameter("into", Default.IT_AS_VALUE, "{n: count(it)}"),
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
        input_lqp = call.argument("input").lqp
        input_type = input_lqp.output_type
        input_struct = element_kind(input_type)
        if not isinstance(input_struct, StructType):
            raise AnnotationError("group requires a struct", call.span)
        input_cardinality = cardinality_of(input_type)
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
        # `it.grade`, `it.(grade)`, `it.(it).grade`, or a sibling that reads it.
        def is_element_field(name: str, key_field: lqp.LQPNode) -> bool:
            match projected_value(key_field):
                case lqp.FieldAccessNode(producer=producer, field_name=field_name):
                    if field_name != name:
                        return False
                    return projected_value(producer) is projected_value(input_lqp)
                case _:
                    return False

        match key_lqp:
            case lqp.StructNode(fields=key_fields):
                pass
            case lqp.LiftNode(producer=lqp.StructNode(fields=())):
                # `by: {}`, the struct `{}` lifted to the elements.
                key_fields = ()
            case _:
                raise AssertionError("a group key that is not a struct")
        for name, key_field in key_fields:
            if input_struct.has_field(name) and not is_element_field(name, key_field):
                raise AnnotationError(
                    f"group key {name!r} is not a pure field reference; give the key"
                    " another name, e.g. {k: ...}",
                    call.function_span("by", name),
                )

        # The group node keeps the key whole, next to `value`, whose rows drop
        # the fields the key carries.
        key_names = {key_field.name for key_field in key_struct.fields}
        value_type = wrap(
            NqlType(
                StructType(fields=tuple(f for f in input_struct.fields if f.name not in key_names)),
                optional=False,
            ),
            (Axis(Alignment(Minted.VALUE), optional=False),),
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
            output_type=wrap(NqlType(group_struct, optional=False), output_cardinality),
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
        # No query text produced the group node or its `key` read: they span
        # the call.
        call.set_span(group_lqp, call.span)
        call.set_span(group_key_lqp, call.span)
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
            # No query text produced the `value` read either.
            call.set_span(group_value_lqp, call.span)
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

        # One struct per group; without fields, the struct `{}` lifted to
        # the groups.
        output_struct_type = NqlType(
            StructType(fields=(*key_struct.fields, *into_struct.fields)), optional=False
        )
        output_fields = (*key_field_lqps, *into_field_lqps)
        if not output_fields:
            empty_struct = lqp.StructNode.empty()
            call.set_span(empty_struct, call.span)
            return lqp.LiftNode(
                output_type=wrap(output_struct_type, output_cardinality),
                producer=empty_struct,
                donor=group_lqp,
                zip_depth=0,
                depth=len(output_cardinality),
            )
        return lqp.StructNode(
            output_type=wrap(output_struct_type, output_cardinality), fields=output_fields
        )


@dataclass(frozen=True)
class FlattenFunction(ListFunction):
    """Concatenates every axis of its input past K into one list, `flatten`."""

    parameters = (positional_parameter("input"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`flatten(x)` concatenates every axis of `x` past the enclosing
        context K into one list, with a fresh alignment, once per row of K.
        `x` needs at least two axes past K: with one it is already a list per
        row of K, and there is nothing to flatten.

        - top level, `flatten(degrees.years.modules)`: `(D, Y, M)` → `(F,)`
        - `degrees.{m: flatten(years.modules)}`: K = `(D,)`, `(D, Y, M)` → `(D, F)`
        - error: `flatten(students)`, one axis past K
        """
        input_lqp = call.argument("input").lqp
        input_type = input_lqp.output_type
        context = call.context
        if len(cardinality_of(input_type)) - len(context) < 2:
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
            output_type=wrap(
                element_of(input_type), (*context, Axis(Alignment(Minted.ROWS), optional=False))
            ),
            input=input_lqp,
        )


@dataclass(frozen=True)
class HasValueFunction(ListFunction):
    """`has_value(x)`: whether `x` is present."""

    parameters = (positional_parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`has_value(x)` tests the outermost `?` of `x` going inward from
        the enclosing context K: once per row of K where `x` is optional
        there, or on a list that is not optional, once per value at its
        first optional level. For `ys: list(int)?`, `has_value(ys)` is one
        bool; for `marks: list(int?)`, one bool per mark."""
        operand = call.argument("operand").lqp
        resolved_depth = outermost_optional_depth(operand.output_type, len(call.context))
        if resolved_depth is None:
            raise AnnotationError("has_value needs an optional value", call.span)
        return lqp.HasValueNode(
            output_type=wrap(
                NqlType(BOOL, optional=False), cardinality_of(operand.output_type)[:resolved_depth]
            ),
            operand=operand,
        )
