from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.planner.scope import (
    BoundNameFrame,
    Context,
    InputField,
    InputFrame,
    Scope,
    resolve,
)
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT, TEXT, TIMESTAMP, TYPE_CATALOG
from nql.types.element import BOOL, TYPE
from nql.types.type import NqlType, wrap
from nql.values import TypeValue
from tests.catalogs import table_alignment


def _resolved(catalog: SchemaCatalog, name: str) -> lqp.LQPNode | InputField | None:
    """What `name` resolves to at the root of a query on `catalog`."""
    resolved = resolve(Scope.root(catalog, TYPE_CATALOG), name)
    if resolved is None:
        return None
    resolution, context = resolved
    assert context == ()
    return resolution


def test_a_type_name_resolves_to_its_type() -> None:
    for primitive in (BOOL, *TYPE_CATALOG.primitives):
        match _resolved(SchemaCatalog(), primitive.name):
            case lqp.LiteralNode(output_type=output_type, value=value):
                assert output_type == NqlType(TYPE, optional=False)
                assert value == TypeValue(primitive, optional=False)
            case other:
                raise AssertionError(f"{primitive.name}: {other!r}")


def test_the_language_s_other_type_names_are_not_names() -> None:
    for name in ("type", "list", "struct"):
        assert _resolved(SchemaCatalog(), name) is None


def test_a_catalog_entry_hides_a_type_of_its_name() -> None:
    catalog = SchemaCatalog()
    catalog.register("timestamp", NqlType(TEXT, optional=False), "noon")
    assert isinstance(_resolved(catalog, "timestamp"), lqp.ScanNode)
    assert TIMESTAMP in TYPE_CATALOG.primitives


def _scan(*axes: Axis) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=wrap(NqlType(INT, optional=False), axes), key="xs")


def _axis() -> Axis:
    return Axis(table_alignment(), optional=False)


def _root() -> Scope:
    return Scope.root(SchemaCatalog(), TYPE_CATALOG)


def test_the_root_context_has_no_inputs() -> None:
    assert _root().context_inputs == frozenset()


def test_a_projection_reads_its_rows_from_its_input() -> None:
    xs = _scan(_axis())
    scope = _root().enter(Context(xs, 1), InputFrame(xs), BoundNameFrame(xs))
    assert scope.context_inputs == {xs}


def test_a_context_that_adds_no_axis_reads_no_rows() -> None:
    value = _scan()
    assert _root().enter(Context(value, 0), BoundNameFrame(value)).context_inputs == frozenset()

    xs = _scan(_axis())
    other = _scan(_axis())
    scope = _root().enter(Context(xs, 1), InputFrame(xs))
    assert scope.enter(Context(other, 1), BoundNameFrame(other)).context_inputs == {xs}


def test_nested_contexts_read_rows_from_each_input() -> None:
    outer_axis = _axis()
    outer = _scan(outer_axis, _axis())
    inner = _scan(outer_axis, _axis())
    scope = _root().enter(Context(outer, 1), BoundNameFrame(outer))
    assert scope.enter(Context(inner, 2), InputFrame(inner)).context_inputs == {outer, inner}


def test_an_input_frame_s_input_is_read_too() -> None:
    # As in `group`'s `into:`, whose fields are read from the groups' elements.
    axis = _axis()
    groups = _scan(axis)
    elements = _scan(axis, _axis())
    scope = _root().enter(Context(groups, 1), InputFrame(elements), BoundNameFrame(elements))
    assert scope.context_inputs == {groups, elements}
