"""End-to-end tests for the schema-less (dyn) pipeline.

The test catalog registers two dyn entries: a top-level dyn-typed table
(modelling a JSON file) and a typed table with a dyn field (modelling an
Iceberg VARIANT column). Each test parses → annotates → builds → executes
and asserts on the runtime value.
"""

from __future__ import annotations

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import (
    Alignment,
    DynType,
    FieldDef,
    IntType,
    NqlType,
    StructType,
    TextType,
)


def dyn_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()

    # Top-level JSON-style dyn table — schema entirely unknown.
    events_alignment = Alignment()
    catalog.register(
        "events",
        DynType(cardinality=(events_alignment,)),
        [
            {"type": "click", "user": "alice", "ts": 1234},
            {"type": "view", "user": "bob", "ts": 1235, "url": "/home"},
            {"type": "click", "user": "alice", "ts": 1240},
        ],
    )

    # Iceberg-style: typed columns plus a VARIANT (dyn) payload.
    log_alignment = Alignment()
    catalog.register(
        "logs",
        StructType(
            fields=(
                FieldDef("ts", IntType()),
                FieldDef("payload", DynType()),
            ),
            cardinality=(log_alignment,),
        ),
        [
            {"ts": 100, "payload": {"level": "info", "msg": "ok"}},
            {"ts": 200, "payload": {"level": "warn", "msg": "slow"}},
        ],
    )

    # A scalar dyn (e.g. a single VARIANT-shaped config blob).
    catalog.register("blob", DynType(), {"name": "Alice", "age": 30})

    return catalog


def _run(source: str) -> object:
    parser = Parser()
    node = parser.parse(source)
    catalog = dyn_catalog()
    annotator = Annotator(catalog)
    annotator.annotate(node)
    builder = Builder(annotator)
    lqp_root = builder.build(node)
    return Executor(catalog).execute(lqp_root)


def _type_of(source: str) -> NqlType:
    parser = Parser()
    node = parser.parse(source)
    annotator = Annotator(dyn_catalog())
    annotator.annotate(node)
    return annotator.type_of(node)


# -- Annotation: dyn propagation -------------------------------------------


def test_dyn_scan_keeps_dyn_type() -> None:
    assert isinstance(_type_of("events"), DynType)


def test_field_access_on_dyn_returns_dyn() -> None:
    t = _type_of("events.type")
    assert isinstance(t, DynType)
    assert len(t.cardinality) == 1


def test_chained_field_access_on_dyn_stays_dyn() -> None:
    assert isinstance(_type_of("blob.address.city"), DynType)


def test_arithmetic_on_dyn_propagates() -> None:
    # `blob.age` is dyn; adding 1 keeps it dyn even though the literal is int.
    assert isinstance(_type_of("blob.age + 1"), DynType)


def test_cast_dyn_to_text_resolves() -> None:
    t = _type_of("events.type::text")
    assert isinstance(t, TextType)
    assert len(t.cardinality) == 1


def test_cast_typed_to_dyn_widens() -> None:
    assert isinstance(_type_of("42::dyn"), DynType)


def test_cast_same_kind_is_noop() -> None:
    assert isinstance(_type_of("42::int"), IntType)


def test_unknown_cast_target_errors() -> None:
    with pytest.raises(AnnotationError, match="unknown cast target"):
        _run("42::banana")


def test_struct_to_scalar_cast_rejected() -> None:
    with pytest.raises(AnnotationError, match="cast from struct"):
        _run("{x: 1}::int")


# -- Annotation: projection over dyn input ---------------------------------


def test_projection_on_dyn_produces_struct_of_dyn() -> None:
    t = _type_of("events{type, user}")
    assert isinstance(t, StructType)
    assert len(t.cardinality) == 1
    assert [f.name for f in t.fields] == ["type", "user"]
    assert all(isinstance(f.field_type, DynType) for f in t.fields)


def test_star_on_dyn_rejected() -> None:
    with pytest.raises(AnnotationError, match="'\\*' not supported on dyn"):
        _run("events{*}")


def test_dyn_projection_with_cast_to_typed_field() -> None:
    t = _type_of("events{type: type::text, user: user::text}")
    assert isinstance(t, StructType)
    assert all(isinstance(f.field_type, TextType) for f in t.fields)


# -- Execution: dyn data flow ----------------------------------------------


def test_execute_scalar_dyn_field_access() -> None:
    assert _run("blob.name") == "Alice"


def test_execute_dyn_table_field_access() -> None:
    assert _run("events.type") == ["click", "view", "click"]


def test_execute_dyn_projection() -> None:
    assert _run("events{type, user}") == [
        {"type": "click", "user": "alice"},
        {"type": "view", "user": "bob"},
        {"type": "click", "user": "alice"},
    ]


def test_execute_dyn_arithmetic_at_runtime() -> None:
    assert _run("blob.age + 1") == 31


def test_execute_typed_table_with_dyn_field() -> None:
    # `payload.level` is dyn @ E — runtime walks through the level dim.
    assert _run("logs.payload.level") == ["info", "warn"]


def test_execute_cast_dyn_to_text_passes() -> None:
    assert _run("blob.name::text") == "Alice"


def test_execute_cast_dyn_to_int_fails_on_string() -> None:
    with pytest.raises(ExecutionError, match="expected int"):
        _run("blob.name::int")


def test_execute_cast_dyn_to_int_succeeds_on_number() -> None:
    assert _run("blob.age::int") == 30


def test_execute_cast_table_dyn_to_text_per_row() -> None:
    # Walks the row dimension and checks each leaf.
    assert _run("events.type::text") == ["click", "view", "click"]


def test_execute_cast_dyn_to_int_after_arithmetic() -> None:
    # `blob.age + 1` is dyn at runtime — cast pins it back to int.
    assert _run("(blob.age + 1)::int") == 31


def test_execute_typed_to_dyn_is_passthrough() -> None:
    assert _run("42::dyn") == 42


def test_execute_dyn_projection_with_typed_cast_field() -> None:
    assert _run("events{type: type::text}") == [
        {"type": "click"},
        {"type": "view"},
        {"type": "click"},
    ]


# -- Execution: missing-key behaviour --------------------------------------


def test_execute_missing_dyn_field_raises_at_runtime() -> None:
    # Only the second event has `url`. Per the design, missing keys raise
    # rather than null-propagate.
    with pytest.raises(KeyError):
        _run("events.url")


# -- Composite cast targets: struct, array, table --------------------------


def test_cast_dyn_to_struct_resolves_typed_struct() -> None:
    t = _type_of("blob::{name: text, age: int}")
    assert isinstance(t, StructType)
    assert [(f.name, type(f.field_type).__name__) for f in t.fields] == [
        ("name", "TextType"),
        ("age", "IntType"),
    ]


def test_execute_cast_dyn_to_struct_passes_when_shape_matches() -> None:
    assert _run("blob::{name: text, age: int}") == {"name": "Alice", "age": 30}


def test_execute_cast_dyn_to_struct_fails_on_missing_field() -> None:
    # `blob` lacks an `email` field — the runtime check raises.
    with pytest.raises(ExecutionError, match="missing field 'email'"):
        _run("blob::{name: text, email: text}")


def test_execute_cast_dyn_to_struct_fails_on_wrong_field_type() -> None:
    with pytest.raises(ExecutionError, match="expected text"):
        _run("blob::{name: text, age: text}")


def test_cast_dyn_to_array_of_int_resolves_to_list_cardinality() -> None:
    # `blob.tags` does not exist; use `events`-style: cast a known scalar
    # dyn field to an array of int. Use a dedicated catalog blob.
    catalog = SchemaCatalog()
    catalog.register("nums", DynType(), [1, 2, 3])
    parser = Parser()
    node = parser.parse("nums::[int]")
    annotator = Annotator(catalog)
    t = annotator.annotate(node)
    assert isinstance(t, IntType)
    assert len(t.cardinality) == 1


def test_execute_cast_dyn_to_array_of_int() -> None:
    catalog = SchemaCatalog()
    catalog.register("nums", DynType(), [1, 2, 3])
    parser = Parser()
    node = parser.parse("nums::[int]")
    annotator = Annotator(catalog)
    annotator.annotate(node)
    builder = Builder(annotator)
    lqp_root = builder.build(node)
    assert Executor(catalog).execute(lqp_root) == [1, 2, 3]


def test_execute_cast_dyn_to_array_of_int_fails_on_non_list() -> None:
    with pytest.raises(ExecutionError, match="cast expected list"):
        _run("blob::[int]")


def test_execute_cast_dyn_to_table_of_struct() -> None:
    # An Iceberg-style VARIANT column whose payloads are uniform — cast
    # the whole `events` table to a typed table of structs.
    assert _run("events::[{type: text, user: text}]") == [
        {"type": "click", "user": "alice"},
        {"type": "view", "user": "bob"},
        {"type": "click", "user": "alice"},
    ]


def test_execute_cast_dyn_to_table_fails_on_non_uniform_rows() -> None:
    # The second row has an extra `url`, but the cast schema doesn't
    # require it; it should still pass because we only check declared
    # fields. Conversely, requiring `url` fails because not every row
    # has it.
    with pytest.raises(ExecutionError, match="missing field 'url'"):
        _run("events::[{type: text, url: text}]")


def test_execute_cast_dyn_field_to_struct_per_row() -> None:
    # `logs.payload` is `dyn @ row` — cast each payload to a typed struct.
    assert _run("logs.payload::{level: text, msg: text}") == [
        {"level": "info", "msg": "ok"},
        {"level": "warn", "msg": "slow"},
    ]


def test_filter_on_dyn_table_with_cast_predicate() -> None:
    # Dyn input is allowed for filter; the predicate's runtime check
    # (cast → equality) decides which rows survive.
    assert _run('events[type::text = "click"]') == [
        {"type": "click", "user": "alice", "ts": 1234},
        {"type": "click", "user": "alice", "ts": 1240},
    ]


def test_filter_on_dyn_then_cast_to_typed_table() -> None:
    assert _run('events[type::text = "click"]::[{type: text, user: text}]') == [
        {"type": "click", "user": "alice"},
        {"type": "click", "user": "alice"},
    ]


def test_execute_cast_dyn_to_nested_struct() -> None:
    catalog = SchemaCatalog()
    catalog.register(
        "config",
        DynType(),
        {"name": "Alice", "scores": [80, 90, 100]},
    )
    parser = Parser()
    node = parser.parse("config::{name: text, scores: [int]}")
    annotator = Annotator(catalog)
    annotator.annotate(node)
    builder = Builder(annotator)
    lqp_root = builder.build(node)
    assert Executor(catalog).execute(lqp_root) == {"name": "Alice", "scores": [80, 90, 100]}
