from nql.planner.lqp_format import TypeFormatter
from nql.tooling.type_text import format_wrapped
from nql.types import Alignment, FieldDef, IntType, StructType, TextType


def _nested_type() -> StructType:
    outer, inner = Alignment(), Alignment()
    item = StructType(
        fields=(FieldDef("name", TextType()), FieldDef("quantity", IntType())),
        cardinality=(inner,),
    )
    return StructType(
        fields=(FieldDef("id", IntType()), FieldDef("items", item)),
        cardinality=(outer,),
    )


def test_format_wrapped_keeps_a_fitting_type_on_one_line() -> None:
    assert (
        format_wrapped(TypeFormatter(), _nested_type(), 80)
        == "{id: int, items: {name: text, quantity: int} @ (B,)} @ (A,)"
    )


def test_format_wrapped_breaks_only_structs_that_do_not_fit() -> None:
    assert format_wrapped(TypeFormatter(), _nested_type(), 45) == (
        "{\n  id: int,\n  items: {name: text, quantity: int} @ (B,)\n} @ (A,)"
    )


def test_format_wrapped_breaks_nested_structs() -> None:
    assert format_wrapped(TypeFormatter(), _nested_type(), 20) == (
        "{\n  id: int,\n  items: {\n    name: text,\n    quantity: int\n  } @ (B,)\n} @ (A,)"
    )
