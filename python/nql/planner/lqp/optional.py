"""Building on optional values."""

from collections.abc import Callable

from nql.planner import lqp
from nql.types import optional_at, with_optional_at


def skipping_null(
    input_lqp: lqp.LQPNode, depth: int, build: Callable[[lqp.LQPNode], lqp.LQPNode]
) -> lqp.LQPNode:
    """`build` applied to `input_lqp`, skipping null (docs/types.md). Where
    the value `depth` levels in, one per row of the enclosing context `K`,
    is optional, `build` gets it made present (a SkipNullNode), and the
    result is null where it is null (a RestoreNullNode). Otherwise `build`
    gets `input_lqp` as it is."""
    input_type = input_lqp.output_type
    if not optional_at(input_type, depth):
        return build(input_lqp)
    present = lqp.SkipNullNode(
        output_type=with_optional_at(input_type, depth, optional=False),
        input=input_lqp,
        depth=depth,
    )
    result = build(present)
    return lqp.RestoreNullNode(
        output_type=with_optional_at(result.output_type, depth, optional=True),
        value=result,
        mask=input_lqp,
        depth=depth,
    )
