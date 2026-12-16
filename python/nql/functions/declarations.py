"""The declarations of the functions a query calls: list functions, with
their parameters, and scalar functions, the operators among them; and how
each call is typed and builds its LQP node. The LQP builder types a call
through them; what a node holds for the executor is in
`nql.functions.kernels`."""

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field
from enum import Enum
from typing import ClassVar

from nql.errors import AnnotationError, UnsupportedError, singleton_message
from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    AggregateSignature,
    ScalarApply,
    ScalarOp,
    ScalarSignature,
    compare_for_equality,
    compare_in_order,
    sort_key,
)
from nql.functions.signatures import (
    NoSignature,
    Signature,
    SignatureChoice,
    check_signatures,
    choose_signature,
)
from nql.planner import lqp
from nql.span import Span
from nql.types.alignments import with_fresh_first_lists
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted, same_cardinality
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import BOOL, FieldDef, ListType, PrimitiveType, StructType
from nql.types.type import (
    NqlType,
    cardinality_of,
    effective_field_type,
    element_kind,
    element_of,
    is_optional_at,
    is_optional_from,
    optional_anywhere,
    same_type,
    strip,
    struct_element,
    wrap,
)
from nql.values import Value


class Default(Enum):
    """An argument the LQP builder supplies when a call leaves out a
    parameter."""

    # The whole element, the `{*}` struct: group's `by:` key.
    ALL_FIELDS = "all_fields"
    # The applied-to list as `value`, the `{value: it}` struct: group's `into:`.
    IT_AS_VALUE = "it_as_value"
    # The element itself, `it`: sort's `by:`, which sort lowers itself to the
    # element.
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


@dataclass(frozen=True)
class Argument:
    """A `VALUE` argument of a call: its LQP, and its source span, the
    argument as the query writes it."""

    lqp: lqp.LQPNode
    span: Span


class Call(ABC):
    """A call of a function, as the function's `build` sees it: the
    call's span and context K, the type catalog, and its arguments, each
    built when the function asks for it, in the scoping its parameter
    declares. A function asks for each argument the call gives exactly
    once."""

    @property
    @abstractmethod
    def span(self) -> Span: ...

    @property
    @abstractmethod
    def context(self) -> Cardinality: ...

    @property
    @abstractmethod
    def type_catalog(self) -> TypeCatalog:
        """The type catalog, whose implicit conversions a function chooses
        its signature with."""

    @abstractmethod
    def uses_default_argument(self, name: str) -> bool:
        """Whether the call leaves out the argument for `name`, so that it
        takes the parameter's default."""

    @abstractmethod
    def argument(self, name: str) -> Argument:
        """The `VALUE` argument `name`: its LQP and where the query writes
        it."""

    @abstractmethod
    def positional_arguments(self) -> tuple[Argument, ...]:
        """Each positional argument of a scalar function's call, in order,
        built in the call's scope: an operator's operands, or the arguments
        a call by name writes."""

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
    ) -> lqp.ProjectionNode:
        """The projection of a `FUNCTION` argument applied to each immediate
        element of `to`, one axis past the call's context K, whose fields are
        in scope by name (as lists when the element is a list); its binder,
        or `it`, names the element. Given `it`, a node whose cardinality
        starts with `to`'s, the argument binds `it`, or its binder's name, to
        it instead of the element, and its elements' fields are in scope by
        name, as lists when `it` is longer than `to`; `*` expands them
        (`group`'s `into:`, applied to the key)."""

    @abstractmethod
    def set_span(self, node: lqp.LQPNode, span: Span) -> None:
        """Shows `node`, which the function built, as coming from `span` of
        the query. A node a list function built and leaves without a span
        shows the call's."""

    @abstractmethod
    def function_span(self, name: str, field: str) -> Span:
        """The span of the field of the `FUNCTION` argument `name`, already
        applied, that produced its output field `field`."""


@dataclass(frozen=True)
class Function(ABC):
    """A function a query calls, by its name or, for an operator, by its
    symbol or keyword (`+`, `and`). Each subclass is one way the planner and
    executor handle a function.

    `build` types a call and builds its LQP node. It asks the call for each
    argument when it needs it, so it decides the order of its checks."""

    name: str

    @abstractmethod
    def build(self, call: Call) -> lqp.LQPNode: ...


@dataclass(frozen=True)
class ListFunction(Function):
    """A function that takes its input whole at its enclosing context K: an
    aggregate, `group`, `flatten`, `sort` or `has_value`. Each subclass declares the
    parameters all its instances share: positional ones, passed by position
    only, then named ones."""

    positional_parameters: ClassVar[tuple[Parameter, ...]]
    named_parameters: ClassVar[tuple[NamedParameter, ...]] = ()


@dataclass(frozen=True)
class ScalarFunction(Function, ScalarOp):
    """A function applied pointwise to single values, at most one of its
    arguments a list in each row of the context K, lifted as an operator's
    operand is (docs/language/operators.md). The operators other than `??`
    are scalar functions. Its arguments are positional, as many as one of
    its `arities`; `build` asks `signature_for` for the signature for the
    arguments' element types and builds a `FunctionNode`. Each subclass is
    one way of finding that signature."""

    def build(self, call: Call) -> lqp.LQPNode:
        arguments = call.positional_arguments()
        elements = tuple(element_of(argument.lqp.output_type) for argument in arguments)
        match self.signature_for(elements, call.type_catalog):
            case str(message):
                raise AnnotationError(message, call.span)
            case ScalarSignature() as signature:
                pass
        # Each argument the signature takes converted is cast first, so one
        # that is lifted below is converted once per row of the context.
        converted = tuple(
            _converted(call, argument, element, parameter)
            for argument, element, parameter in zip(
                arguments, elements, signature.parameters, strict=True
            )
        )
        match converted:
            case (operand,):
                return lqp.FunctionNode(
                    output_type=wrap(signature.result, cardinality_of(operand.output_type)),
                    signature=signature,
                    arguments=(operand,),
                )
            case (left, right):
                return self._build_binary(call, signature, left, right, arguments)
            case _:
                raise AssertionError(f"{self.name}: {len(converted)} arguments")

    def _build_binary(
        self,
        call: Call,
        signature: ScalarSignature,
        left: lqp.LQPNode,
        right: lqp.LQPNode,
        arguments: tuple[Argument, ...],
    ) -> lqp.LQPNode:
        """Both operands start with the context K. At least one must be at
        exactly K, one value per row; it is lifted to the other. Two operands
        that are both lists in each row are a type error: which of their
        elements pair is not decided by their cardinalities."""
        left_argument, right_argument = arguments
        depth = len(call.context)
        assert same_cardinality(cardinality_of(left.output_type)[:depth], call.context)
        assert same_cardinality(cardinality_of(right.output_type)[:depth], call.context)
        left_is_list = len(cardinality_of(left.output_type)) > depth
        right_is_list = len(cardinality_of(right.output_type)) > depth
        if left_is_list and right_is_list:
            raise AnnotationError(
                f"operator '{self.name}' cannot be applied between two lists;"
                " write it inside a value projection, e.g. items.(count * price)",
                call.span,
            )
        cardinality = cardinality_of(left.output_type if left_is_list else right.output_type)
        # The shorter operand is one value per row of the context: pair it
        # with those rows.
        lifted_left = call.lift(left, right, left_argument.span)
        lifted_right = call.lift(right, lifted_left, right_argument.span)
        return lqp.FunctionNode(
            # The lifted operands share their axes, so only the element can
            # differ.
            output_type=wrap(signature.result, cardinality),
            signature=signature,
            arguments=(lifted_left, lifted_right),
        )


@dataclass(frozen=True)
class DeclaredScalarFunction(ScalarFunction):
    """A scalar function declared by signatures, each for one or two
    primitives (`-` has both): the signature for a call's arguments is the
    declared one needing the fewest implicit conversions
    (`choose_signature`), and a null argument gives null."""

    signatures: tuple[Signature[ScalarApply], ...]

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, frozenset({1, 2}))

    @property
    def arities(self) -> frozenset[int]:
        return frozenset(len(signature.parameters) for signature in self.signatures)

    def signature_for(
        self, arguments: tuple[NqlType, ...], type_catalog: TypeCatalog
    ) -> ScalarSignature | str:
        return _chosen_signature(self, self.signatures, arguments, type_catalog)


@dataclass(frozen=True)
class EqualityFunction(ScalarFunction):
    """`=` (`equal`) or `!=`: whether two values with equality are equal
    (`compare_for_equality`). Two values of one primitive with equality
    compare as the type catalog's `Comparison` for it says; an argument of
    another primitive is converted by an implicit cast where one is
    declared: `1 = 1.0` compares two floats. Two structs compare when they
    are the same type apart from `?`, every field with equality, field by
    field."""

    equal: bool = field(kw_only=True)

    @property
    def arities(self) -> frozenset[int]:
        return frozenset({2})

    def signature_for(
        self, arguments: tuple[NqlType, ...], type_catalog: TypeCatalog
    ) -> ScalarSignature | str:
        def apply_for(element: NqlType) -> ScalarApply:
            compare = compare_for_equality(element, type_catalog)

            def apply(left: Value, right: Value) -> Value:
                match compare(left, right):
                    case bool(equal):
                        return equal == self.equal
                    case unknown:
                        return unknown

            return apply

        return _comparison_signature(
            self, arguments, type_catalog, ordered=False, apply_for=apply_for
        )


@dataclass(frozen=True)
class OrderFunction(ScalarFunction):
    """`<`, `<=`, `>` or `>=`: whether two ordered values are in the order
    `holds` says (`compare_in_order`). `holds` is the Python comparison
    (`operator.lt` for `<`) that holds between the sign of the left value's
    place against the right's (-1 before, 0 equal, 1 after) and 0. Two
    values of one ordered primitive compare as the type catalog's
    `Comparison` for it orders them; an argument of another primitive is
    converted by an implicit cast where one is declared: `1 < 1.5` compares
    two floats. Two structs compare when they are the same type apart from
    `?`, every field ordered, field by field."""

    holds: Callable[[int, int], bool] = field(kw_only=True)

    @property
    def arities(self) -> frozenset[int]:
        return frozenset({2})

    def signature_for(
        self, arguments: tuple[NqlType, ...], type_catalog: TypeCatalog
    ) -> ScalarSignature | str:
        def apply_for(element: NqlType) -> ScalarApply:
            compare = compare_in_order(element, type_catalog)

            def apply(left: Value, right: Value) -> Value:
                match compare(left, right):
                    case int(sign):
                        return self.holds(sign, 0)
                    case unknown:
                        return unknown

            return apply

        return _comparison_signature(
            self, arguments, type_catalog, ordered=True, apply_for=apply_for
        )


# The names of a binary operator's parameters.
_LEFT_RIGHT = ("left", "right")


def _comparison_signature(
    function: ScalarFunction,
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
    *,
    ordered: bool,
    apply_for: Callable[[NqlType], ScalarApply],
) -> ScalarSignature | str:
    """A comparison's signature for two arguments: an order (`ordered`) or
    equality. Two structs of one type apart from `?` take each argument's
    own type, and the result may be null where either may be at any level.
    Otherwise one signature per primitive with an order (or equality), two
    of it giving a bool, chosen with implicit casts (`_chosen_signature`).
    `apply_for` gives the implementation for an element type."""
    # Two structs of one type apart from `?`.
    match arguments:
        case (
            NqlType(kind=StructType()) as left,
            NqlType(kind=StructType()) as right,
        ) if same_type(left, right, alignments=False, optional=False):
            return _struct_comparison_signature(
                function, left, right, type_catalog, ordered=ordered, apply_for=apply_for
            )
        case _:
            pass

    # Two values of one primitive with the order (or equality), after an
    # implicit cast.
    signatures: list[Signature[ScalarApply]] = []
    for primitive in (BOOL, *type_catalog.primitives):
        element = NqlType(primitive, optional=False)
        if comparison_problem(element, type_catalog, ordered=ordered) is not None:
            continue
        signatures.append(
            Signature((primitive, primitive), BOOL, apply_for(element), parameter_names=_LEFT_RIGHT)
        )
    return _chosen_signature(function, tuple(signatures), arguments, type_catalog)


def _struct_comparison_signature(
    function: ScalarFunction,
    left: NqlType,
    right: NqlType,
    type_catalog: TypeCatalog,
    *,
    ordered: bool,
    apply_for: Callable[[NqlType], ScalarApply],
) -> ScalarSignature | str:
    """A comparison's signature for two structs of one type apart from `?`:
    each parameter takes its argument's own type, and the result may be null
    where either struct may be at any level."""
    if (problem := comparison_problem(left, type_catalog, ordered=ordered)) is not None:
        return f"operator '{function.name}' not supported for these types: {problem}"
    return ScalarSignature(
        declared_by=function,
        parameters=(left, right),
        result=NqlType(BOOL, optional=optional_anywhere(left) or optional_anywhere(right)),
        apply=apply_for(NqlType(left.kind, optional=False)),
        parameter_names=_LEFT_RIGHT,
    )


def comparison_problem(element: NqlType, type_catalog: TypeCatalog, *, ordered: bool) -> str | None:
    """Why values of `element` have no order (`ordered`) or no equality, or
    None when they have it: a primitive as the type catalog's `Comparison`
    for it says; a struct when every field has it; a list never. A field is
    named by its path: `field 'a.t' is a list`."""
    trait = "order" if ordered else "equality"
    match element.kind:
        case PrimitiveType() as primitive:
            comparison = type_catalog.comparison(primitive)
            if comparison is None:
                return f"'{primitive.name}' has no {trait}"
            if not ordered:
                return None
            if not comparison.ordered:
                return f"'{primitive.name}' has no {trait}"
            return None
        case StructType():
            return _field_problem(element, "", type_catalog, ordered=ordered)
        case ListType():
            return f"a list has no {trait}"


def _field_problem(
    struct: NqlType, path: str, type_catalog: TypeCatalog, *, ordered: bool
) -> str | None:
    """Why a field of `struct`, whose fields' paths start with `path`, has
    no order (`ordered`) or no equality, or None when every field has it."""
    struct_kind = struct.kind
    assert isinstance(struct_kind, StructType)
    trait = "order" if ordered else "equality"
    for field_def in struct_kind.fields:
        field_path = f"{path}{field_def.name}"
        match field_def.field_type.kind:
            case ListType():
                return f"field '{field_path}' is a list"
            case StructType():
                nested = _field_problem(
                    field_def.field_type, f"{field_path}.", type_catalog, ordered=ordered
                )
                if nested is not None:
                    return nested
            case PrimitiveType() as primitive:
                if comparison_problem(field_def.field_type, type_catalog, ordered=ordered):
                    return f"field '{field_path}' is a '{primitive.name}', which has no {trait}"
    return None


def _chosen_signature(
    function: ScalarFunction,
    signatures: tuple[Signature[ScalarApply], ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
) -> ScalarSignature | str:
    """`function`'s signature for `arguments`: the one of the declared
    `signatures` needing the fewest implicit conversions
    (`choose_signature`), each parameter taking its argument converted to
    the declared primitive, and a null argument giving null; or the message
    saying why there is none."""
    # The error texts name an operator, as every scalar function is one.
    match arguments:
        case (_,):
            what, types = f"unary '{function.name}'", "this type"
        case _:
            what, types = f"operator '{function.name}'", "these types"
    kinds = tuple(element_kind(argument) for argument in arguments)
    if not signatures:
        return f"{what} not supported for {types}"
    match choose_signature(signatures, kinds, type_catalog):
        case NoSignature.NONE_FITS:
            return f"{what} not supported for {types}"
        case NoSignature.TIE:
            return (
                f"{what} is ambiguous for {types}:"
                " several signatures need the same number of conversions"
            )
        case SignatureChoice(signature=declared):
            pass
    return ScalarSignature(
        declared_by=function,
        parameters=tuple(
            NqlType(parameter, optional=argument.optional)
            for parameter, argument in zip(declared.parameters, arguments, strict=True)
        ),
        result=NqlType(declared.result, optional=any(argument.optional for argument in arguments)),
        apply=declared.apply,
        parameter_names=declared.parameter_names,
    )


def _converted(call: Call, argument: Argument, element: NqlType, parameter: NqlType) -> lqp.LQPNode:
    """`argument`, whose elements have type `element`, cast to `parameter`
    by the conversion the type catalog declares implicit, or as it is where
    its signature takes it unconverted; the cast's source is the argument."""
    if parameter.kind == element.kind:
        return argument.lqp
    conversion = call.type_catalog.implicit_conversion(
        element_kind(element), element_kind(parameter)
    )
    assert conversion is not None, f"no implicit conversion from {element} to {parameter}"
    return call.cast(argument.lqp, conversion, argument.span)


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

    signatures: tuple[Signature[AggregateApply], ...]
    optional_result: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, frozenset({1}))

        # Each signature names its parameter as the aggregate does.
        operand_names = tuple(parameter.name for parameter in self.positional_parameters)
        for signature in self.signatures:
            assert signature.parameter_names == operand_names, (
                f"{self.name}: signature names {signature.parameter_names}, not {operand_names}"
            )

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
            element=NqlType(parameter, optional=False),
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
            output_type=wrap(
                NqlType(
                    StructType(fields=(*key_struct.fields, *into_struct.fields)), optional=False
                ),
                output_cardinality,
            ),
            fields=(*key_field_lqps, *into_field_lqps),
            input=group_lqp,
        )


@dataclass(frozen=True)
class SortFunction(ListFunction):
    """Reorders the immediate elements of its input by a key, `sort`."""

    positional_parameters = (Parameter("input"),)
    named_parameters = (
        NamedParameter("by", Default.ELEMENT, scoping=Scoping.FUNCTION, example="{amount}"),
    )

    def build(self, call: Call) -> lqp.LQPNode:
        """`sort(x, by: {k1, k2})` reorders the immediate elements of `x`,
        once per row of the enclosing context K, stably
        (docs/language/sort.md). The `by:` struct is the key: it is evaluated
        once per immediate element of `x`, like the struct of `x.{...}`, with
        the element's fields in scope and `it` the element, a list when `x`
        has more axes past K. The elements are ordered by the key's fields
        in order, as `<` orders them, null after every present value.
        Without `by:` the key is the element, which must then not be a list.
        An element that is a list moves whole.

        - top level, `sort(transactions, by: {ts})`: `(T,)` → `(S,)`
        - `courses.{l: sort(lectures, by: {week})}`: K = `(C,)`,
          `(C, L)` → `(C, S)`
        - `sort(degrees.years, by: {n: count(it)})`: `(D, Y)` → `(S, Y)`
        - error: `sort(degrees.years, by: {year})`, each `year` is a list
        """
        input_lqp = call.argument("input").lqp
        input_type = input_lqp.output_type
        input_cardinality = cardinality_of(input_type)
        context_depth = len(call.context)
        if len(input_cardinality) <= context_depth:
            raise AnnotationError(singleton_message("sort", call.context), call.span)

        # Sorting an optional list, or a list of optional lists, is not
        # supported yet; optional elements sort, null last.
        if any(axis.optional for axis in input_cardinality[context_depth:]):
            raise UnsupportedError(
                "sort of an optional list or a list of optional lists is not supported yet",
                call.span,
            )

        # The key: the element, or the `by:` struct, one per element.
        key_lqp: lqp.LQPNode
        if call.uses_default_argument("by"):
            if len(input_cardinality) > context_depth + 1:
                raise AnnotationError("sort key is not ordered: each element is a list", call.span)
            key_lqp = input_lqp
        else:
            key_lqp = call.apply_argument("by", to=input_lqp)
        key_element = element_of(key_lqp.output_type)
        if (
            problem := comparison_problem(key_element, call.type_catalog, ordered=True)
        ) is not None:
            raise AnnotationError(f"sort key is not ordered: {problem}", call.span)

        # The sorted list mints a fresh alignment; the axes inside each
        # element are kept.
        return lqp.SortNode(
            output_type=wrap(
                element_of(input_type),
                (
                    *call.context,
                    Axis(Alignment(Minted.ROWS), optional=False),
                    *input_cardinality[context_depth + 1 :],
                ),
            ),
            input=input_lqp,
            key=key_lqp,
            sort_key=sort_key(key_element, call.type_catalog),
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

    positional_parameters = (Parameter("operand"),)

    def build(self, call: Call) -> lqp.LQPNode:
        """`has_value(x)` tests `x` once per row of the enclosing context K,
        and does not lift over a list: for `ys: list(int)?`, `has_value(ys)`
        is one bool."""
        operand = call.argument("operand").lqp
        if not is_optional_at(operand.output_type, len(call.context)):
            raise AnnotationError("has_value needs an optional value", call.span)
        return lqp.HasValueNode(
            output_type=wrap(NqlType(BOOL, optional=False), call.context),
            operand=operand,
        )
