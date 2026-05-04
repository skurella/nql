from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, IntType, StructType, TextType


def good_query_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()

    catalog.register("x", IntType(), 42)
    catalog.register(
        "pt",
        StructType(fields=(FieldDef("x", IntType()), FieldDef("y", IntType()))),
        {"x": 3, "y": 4},
    )

    order_alignment = Alignment()
    order_type = StructType(
        fields=(FieldDef("order_id", IntType()), FieldDef("total", IntType())),
        cardinality=(order_alignment,),
    )
    return_alignment = Alignment()
    return_type = StructType(
        fields=(FieldDef("return_id", IntType()),),
        cardinality=(return_alignment,),
    )
    customer_alignment = Alignment()
    catalog.register(
        "customers",
        StructType(
            fields=(
                FieldDef("name", TextType()),
                FieldDef("age", IntType()),
                FieldDef("orders", order_type),
                FieldDef("returns", return_type),
            ),
            cardinality=(customer_alignment,),
        ),
        [
            {
                "name": "Alice",
                "age": 30,
                "orders": [{"order_id": 101, "total": 12}, {"order_id": 102, "total": 8}],
                "returns": [{"return_id": 1001}, {"return_id": 1002}],
            },
            {
                "name": "Bob",
                "age": 25,
                "orders": [{"order_id": 201, "total": 5}],
                "returns": [{"return_id": 2001}],
            },
            {"name": "Cara", "age": 41, "orders": [], "returns": []},
        ],
    )
    sales_alignment = Alignment()
    catalog.register(
        "sales",
        StructType(
            fields=(FieldDef("total", IntType()),),
            cardinality=(sales_alignment,),
        ),
        [{"total": 100}, {"total": 50}, {"total": 75}],
    )
    return catalog


GOOD_QUERIES = [
    "42",
    "0",
    "3.14",
    "0.5",
    '"hello"',
    "true",
    "false",
    "{}",
    "{x: 1}",
    '{name: "Alice", age: 42}',
    "{outer: {inner: 1}}",
    "{point: {x: 1, y: 2}}",
    "{x: 1}.x",
    '{name: "Alice"}.name',
    "{a: {b: 99}}.a.b",
    "1 + 2",
    "1 + 2.0",
    "10 - 3",
    "2 * 3",
    "2 * 3 + 1",
    "(1 + 2) * 3",
    "11 / 2",
    "10 / -4.0",
    "-5",
    "-(2 + 3)",
    "{x: 3}.x * 2",
    "{x: 1, y: 2}{x}",
    "{x: 1}{x}",
    "{x: 1}{x: x}",
    "{x: 2}{z: x * 3}",
    "{x: 1, y: 2}{*}",
    "{x: 1}{*, y: x + 1}",
    "{a: 1, b: a + 1}",
    "{a: 1}{b: a, c: b + 2}",
    "{a: 1, b: 2}{a, b}",
    "{x: 1}{a: 2, b: a * x}",
    "{a: 1, b: {c: a + 1}}",
    "{x: 1, y: 2}{a: x + y}{b: a * 2}",
    "{x: 1}{}",
    "{x: 1, y: 2}{x: 99, *}",
    "{a: 1, b: {c: a}}",
    "x * 2",
    "pt.x",
    "pt.x + pt.y",
    "pt{x}",
    "pt{doubled_x: x * 2}",
    "pt{*}",
    "{x: 1, y: x + 1}.y",
    "customers",
    "customers.name",
    "customers.age",
    "customers{name, age}",
    "customers{a: age}",
    "customers{a: age, b: age}",
    "customers{a: age + age}",
    "customers{*}",
    "customers{x: age}{y: x}",
    "customers{}",
    "customers{name}.name",
    "customers{c: customers.name}",
    "{c: customers, s: sales}",
    "{c_name: customers.name}",
    "{a: customers, b: customers}",
    "customers{orders}",
]
