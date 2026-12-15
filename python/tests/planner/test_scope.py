from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.planner.scope import InputField, Scope, resolve
from nql.types.default_catalog import TEXT, TIMESTAMP, TYPE_CATALOG
from nql.types.element import BOOL, TYPE
from nql.types.type import NqlType
from nql.values import TypeValue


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
