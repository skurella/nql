"""The type a cast's target gives, learned by executing the target's LQP while
the plan is being built."""

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.visitor import slots
from nql.planner.scope import Scope
from nql.span import Span
from nql.types.cardinality import same_cardinality
from nql.types.element import TYPE
from nql.types.type import cardinality_of, element_kind, element_of
from nql.values import ErrorValue, TypeValue, Value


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

    # The nodes that supply K's rows: the input of each context that adds an axis.
    row_sources: set[lqp.LQPNode] = set()
    previous_depth = 0
    for context, _ in scope.records:
        if context.input is not None and context.depth > previous_depth:
            row_sources.add(context.input)
        previous_depth = context.depth

    # Walk the target: it may reach a row source or data only as a lift's donor.
    donor_depths: dict[lqp.LQPNode, int] = {}
    reached: set[lqp.LQPNode] = set()

    def walk(node: lqp.LQPNode) -> None:
        if node in row_sources:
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
                for slot in slots(node):
                    walk(slot.child)

    walk(target)

    # A donor not also reached as a value is stood in for by one-element lists around an error.
    known: dict[lqp.LQPNode, Value] = {}
    for donor, depth in donor_depths.items():
        if donor in reached:
            continue
        stand_in: Value = ErrorValue("the cast's target read a stand-in")
        for _ in range(depth):
            stand_in = [stand_in]
        known[donor] = stand_in

    # Execute the target; an error value it holds is the annotation error.
    try:
        value = Executor(catalog, known=known).execute(target)
    except ExecutionError as error:
        raise AnnotationError(str(error), span) from error

    # K stood in as one row: unwrap its levels.
    for _ in context_cardinality:
        assert isinstance(value, list) and len(value) == 1, f"{value!r} is not one row"
        value = value[0]
    assert isinstance(value, TypeValue), f"{value!r} is not a type value"
    return value
