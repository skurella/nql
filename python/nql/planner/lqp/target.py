"""The type a cast's target gives, learned by executing the target's LQP while
the plan is being built."""

from itertools import groupby

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.visitor import slots_of
from nql.planner.scope import InputFrame, Scope
from nql.span import Span
from nql.types.cardinality import same_cardinality
from nql.types.element import TYPE
from nql.types.type import cardinality_of, element_kind, element_of
from nql.values import ErrorValue, TypeValue, Value


def _inputs_of_context(scope: Scope) -> set[lqp.LQPNode]:
    """The inputs of the contexts that add an axis to `K`: the nodes that
    supply `K`'s rows. A context counts once for all its records, and its
    input frames' inputs count too (`group`'s `into:` reads its rows through
    them)."""
    inputs: set[lqp.LQPNode] = set()
    previous_depth = 0
    for context, records in groupby(scope.records, key=lambda record: record[0]):
        adds_axis = context.depth > previous_depth
        previous_depth = context.depth
        if not adds_axis:
            continue
        if context.input is not None:
            inputs.add(context.input)
        for _, frame in records:
            match frame:
                case InputFrame(input_lqp=input_lqp):
                    inputs.add(input_lqp)
                case _:
                    pass
    return inputs


def _stand_ins(
    target: lqp.LQPNode, inputs: set[lqp.LQPNode], span: Span
) -> dict[lqp.LQPNode, Value]:
    """Values to execute `target` with, one for each donor of its lifts that
    it does not also read as a value. Raises `AnnotationError` when `target`
    reaches one of `inputs` or data, other than as a lift's donor."""
    # Walk what the target reads as values, noting each lift's donor with its
    # greatest depth.
    donor_depths: dict[lqp.LQPNode, int] = {}
    reached: set[lqp.LQPNode] = set()

    def walk(node: lqp.LQPNode) -> None:
        if node in inputs:
            raise AnnotationError("the cast's target depends on its row", span)
        if node in reached:
            return
        reached.add(node)
        match node:
            case lqp.ScanNode():
                raise AnnotationError("the cast's target reads data", span)
            case lqp.LiftNode(producer=producer, donor=donor, depth=depth):
                # A lift reads only its donor's lengths: record the donor, don't follow it.
                donor_depths[donor] = max(donor_depths.get(donor, 0), depth)
                walk(producer)
            case _:
                for slot in slots_of(node):
                    walk(slot.child)

    walk(target)

    # A donor not also reached as a value is stood in for by one-element lists around an error.
    stand_ins: dict[lqp.LQPNode, Value] = {}
    for donor, depth in donor_depths.items():
        if donor in reached:
            continue
        stand_in: Value = ErrorValue("the cast's target read a stand-in")
        for _ in range(depth):
            stand_in = [stand_in]
        stand_ins[donor] = stand_in
    return stand_ins


def type_of_target(
    target: lqp.LQPNode, scope: Scope, catalog: SchemaCatalog, span: Span
) -> TypeValue:
    """The type value that a cast's `target`, built in `scope`, gives.

    The target is an ordinary expression, evaluated once per row of the
    enclosing context `K` of `scope`. It must be one type, the same in every
    row, so it may read no data: it is executed here, with `K` standing in as
    one row that it cannot read. `span` is the target's, for the errors.

    Raises `AnnotationError` when the target's cardinality is not `K`'s, its
    element is not a type or is optional, it reads a row of `K` or data, or
    it gives an error value."""
    context_cardinality = scope.context.cardinality

    # The target is one non-optional type per row of `K`.
    target_type = target.output_type
    if not same_cardinality(cardinality_of(target_type), context_cardinality):
        raise AnnotationError("the cast's target is not a type", span)
    if element_kind(target_type) != TYPE:
        raise AnnotationError("the cast's target is not a type", span)
    if element_of(target_type).optional:
        raise AnnotationError("the cast's target is not a type", span)

    # The target may reach `K`'s inputs and data only as a lift's donor.
    inputs = _inputs_of_context(scope)
    stand_ins = _stand_ins(target, inputs, span)

    # Execute the target; an error value it holds is the annotation error.
    try:
        value = Executor(catalog, known=stand_ins).execute(target)
    except ExecutionError as error:
        raise AnnotationError(str(error), span) from error

    # K stood in as one row: unwrap its levels.
    for _ in context_cardinality:
        if not isinstance(value, list):
            raise AnnotationError("the cast's target depends on its row", span)
        if len(value) != 1:
            raise AnnotationError("the cast's target depends on its row", span)
        value = value[0]
    assert isinstance(value, TypeValue), f"{value!r} is not a type value"
    return value
