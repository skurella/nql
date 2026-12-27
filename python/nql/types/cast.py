"""What casting a value of one type to another gives."""

from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import ListType, PrimitiveType
from nql.types.type import NqlType
from nql.values import ListKind, TypeValue


def cast_to(
    value_type: NqlType, to: TypeValue, type_catalog: TypeCatalog
) -> tuple[NqlType, Conversion | None] | None:
    """The type that casting a value of `value_type` to `to` gives, and the
    conversion of its elements, None where they are kept. None when there is
    no such cast.

    `to` names the type of the whole value. A list casts to a list, item by
    item, and a primitive to itself or as the type catalog converts it. The
    output has the alignments of the value and is optional where `to` is."""
    match value_type.kind, to.kind:
        case ListType(alignment=alignment, item=item), ListKind(item=to_item):
            if (item_cast := cast_to(item, to_item, type_catalog)) is None:
                return None
            output_item, conversion = item_cast
            kind = ListType(alignment, output_item)
        case PrimitiveType() as source, PrimitiveType() as kind if source == kind:
            conversion = None
        case PrimitiveType() as source, PrimitiveType() as kind:
            if (conversion := type_catalog.conversion(source, kind)) is None:
                return None
        case _:
            return None
    return NqlType(kind, optional=to.optional), conversion
