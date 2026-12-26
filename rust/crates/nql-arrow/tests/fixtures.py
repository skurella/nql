"""Writes `tests/fixtures/`: files made by pyarrow and duckdb, and for each the
rows pyarrow reads from it, so that `cargo test` needs no Python.

    python tests/fixtures.py
"""

import datetime as dt
import pathlib
import random
import shutil
import sys
from decimal import Decimal

sys.path.insert(0, str(pathlib.Path(__file__).parent))

import duckdb
import pyarrow as pa
import pyarrow.feather as feather
import pyarrow.ipc as ipc
import pyarrow.parquet as pq

from canonical import dump

OUT = pathlib.Path(__file__).parent / "fixtures"
ROWS = 17


def every(values, null_every=5):
    """ROWS values cycling through `values`, with a null now and then."""
    return [None if i % null_every == 3 else values[i % len(values)] for i in range(ROWS)]


def column(kind, values, **options):
    return pa.array(every(values, **options), type=kind)


def scalar_columns():
    big = Decimal("12345678901234567890123456789012345678")
    ints = {
        f"{sign}int{bits}": column(
            getattr(pa, f"{sign}int{bits}")(),
            [0, 2**bits - 1, 1] if sign else [0, -(2 ** (bits - 1)), 2 ** (bits - 1) - 1],
        )
        for sign in ["", "u"]
        for bits in [8, 16, 32, 64]
    }
    nanos = [0, 1, -1, 1_700_000_000_123_456_789, -5_000_000_001]
    stamps = {
        f"timestamp_{unit}{'_utc' if zone else ''}": column(
            pa.timestamp(unit, tz=zone), [n // step for n in nanos]
        )
        for unit, step in [("s", 10**9), ("ms", 10**6), ("us", 1000), ("ns", 1)]
        for zone in [None, "UTC"]
    }
    return ints | stamps | {
        "flag": column(pa.bool_(), [True, False]),
        "float32": column(pa.float32(), [0.1, -0.0, float("nan"), float("inf"), 3.5]),
        "float64": column(pa.float64(), [0.1, 1e300, float("nan"), float("-inf"), -2.5]),
        "price": column(pa.decimal128(10, 2), [Decimal("0.01"), Decimal("-99999999.99"), Decimal("1.50")]),
        "huge": column(pa.decimal128(38, 0), [big, -big, Decimal(0)]),
        "tiny": column(pa.decimal128(38, 38), [Decimal("1e-38"), Decimal("-0.5")]),
        "text": column(pa.string(), ["", "héllo ☃", "x" * 300, "a\"b\\c\n"]),
        "large_text": column(pa.large_string(), ["", "large"]),
        "blob": column(pa.binary(), [b"", b"\x00\xff", b"abc" * 40]),
        "fixed": column(pa.binary(4), [b"abcd", b"\x00\x00\x00\x00"]),
        "date": column(pa.date32(), [dt.date(1970, 1, 1), dt.date(1, 1, 1), dt.date(9999, 12, 31)]),
        "time_s": column(pa.time32("s"), [0, 86_399]),
        "time_ms": column(pa.time32("ms"), [1, 3_723_004]),
        "time_us": column(pa.time64("us"), [1, 3_723_004_005]),
        "time_ns": column(pa.time64("ns"), [1, 3_723_004_005_006]),
        "duration": column(pa.duration("ms"), [0, -1500, 90_000_001]),
        "word": column(pa.dictionary(pa.int8(), pa.string()), ["red", "green", "red", "blue"]),
        "number": column(pa.dictionary(pa.int32(), pa.int64()), [7, 8, 7]),
        "nothing": pa.nulls(ROWS),
    }


def nested_columns():
    line = pa.struct([("sku", pa.string()), ("qty", pa.int32()), ("tags", pa.list_(pa.string()))])
    lines = [
        [],
        [{"sku": "a", "qty": 1, "tags": []}],
        None,
        [None, {"sku": None, "qty": None, "tags": None}, {"sku": "b", "qty": 2, "tags": ["x", None, "y"]}],
        [{"sku": "c", "qty": 3, "tags": ["z"]}] * 4,
    ]
    address = pa.struct([("city", pa.string()), ("geo", pa.struct([("lat", pa.float64()), ("lon", pa.float64())]))])
    required = pa.struct([pa.field("id", pa.int32(), nullable=False), pa.field("name", pa.string())])
    return {
        "lines": pa.array([lines[i % 5] for i in range(ROWS)], pa.list_(line)),
        "address": column(address, [{"city": "Oslo", "geo": {"lat": 59.9, "lon": 10.7}}, {"city": None, "geo": None}]),
        "required": column(required, [{"id": 1, "name": "n"}, {"id": 2, "name": None}]),
        "matrix": column(pa.list_(pa.list_(pa.int64())), [[], [[]], [[1], [2, 3], None], [[None]]]),
        "large_list": column(pa.large_list(pa.int16()), [[1, 2, 3], [], [None]]),
        "pair": column(pa.list_(pa.int32(), 2), [[1, 2], [None, 4]]),
        "map": column(pa.map_(pa.string(), pa.int64()), [[("a", 1)], [], [("b", None), ("c", 3)]]),
        "words": column(pa.list_(pa.dictionary(pa.int32(), pa.string())), [["u", "v"], [], ["v"]]),
    }


def only_ipc():
    """What Parquet does not hold, or pyarrow cannot write to it."""
    return {
        "float16": pa.array([1.5] * ROWS, pa.float32()).cast(pa.float16()),
        "decimal32": column(pa.decimal32(7, 3), [Decimal("1.250"), Decimal("-0.001")]),
        "decimal64": column(pa.decimal64(15, 1), [Decimal("3.5")]),
        "decimal256": column(pa.decimal256(60, 4), [Decimal("1.5"), Decimal("9" * 50), Decimal("-2")]),
        "negative_scale": column(pa.decimal128(5, -2), [Decimal("1200"), Decimal("-300")]),
        "date64": column(pa.date64(), [dt.date(2020, 2, 29)]),
        "interval": column(pa.month_day_nano_interval(), [(1, 2, 3_500_000_000), (0, -1, 0)]),
        "text_view": column(pa.string_view(), ["short", "a much longer string than twelve bytes"]),
        "blob_view": column(pa.binary_view(), [b"short", b"a much longer value than twelve bytes"]),
        "large_blob": column(pa.large_binary(), [b"x"]),
        "list_view": column(pa.list_view(pa.int8()), [[1], [2, 3], []]),
    }


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir()

    table = pa.table(scalar_columns() | nested_columns())
    pq.write_table(table, OUT / "types.parquet", row_group_size=7, compression="zstd")
    dump(pq.read_table(OUT / "types.parquet"), OUT / "types.parquet.json")

    batches = pa.table(scalar_columns() | nested_columns() | only_ipc())
    # Sliced, so that offsets do not start at zero; a file cannot replace
    # dictionaries, a stream can.
    feather.write_feather(batches, OUT / "types.feather", chunksize=9)
    dump(feather.read_table(OUT / "types.feather"), OUT / "types.feather.json")
    with ipc.new_stream(OUT / "stream.arrow", batches.schema) as sink:
        sink.write_table(batches.slice(4, 9), max_chunksize=4)
    with ipc.open_stream(OUT / "stream.arrow") as source:
        dump(source.read_all(), OUT / "stream.arrow.json")

    for name, compression in [("snappy", "snappy"), ("lz4", "lz4"), ("gzip", "gzip")]:
        small = table.select(["int32", "text", "lines"]).slice(0, 6)
        pq.write_table(small, OUT / f"{name}.parquet", compression=compression)
        dump(pq.read_table(OUT / f"{name}.parquet"), OUT / f"{name}.parquet.json")

    parts = OUT / "parts"
    parts.mkdir()
    for i, (rows, nullable) in enumerate([(4, False), (0, False), (3, True)]):
        schema = pa.schema([pa.field("id", pa.int64(), nullable), pa.field("name", pa.string())])
        part = pa.table({"id": range(rows), "name": [f"p{i}-{r}" for r in range(rows)]}, schema=schema)
        pq.write_table(part, parts / f"part-{i}.parquet")

    pruning()
    duckdb.sql(
        f"""copy (select i as id, (i % 7)::utinyint as small, 'item ' || i as name, date '2024-01-01' + (i // 3)::int as day
                  from range(4200) t(i)) to '{OUT}/duckdb.parquet' (row_group_size 2048, compression zstd)"""
    )


def pruning():
    """Row groups whose statistics are easy to get wrong."""
    random.seed(7)
    groups, size = 8, 16
    long = "a long shared prefix that a writer may truncate " * 3

    def per_group(make):
        out = []
        for g in range(groups):
            values = [make(g, i) for i in range(size)]
            if g == 2:
                values = [None] * size
            elif g % 3 == 1:
                values = [None if random.random() < 0.4 else v for v in values]
            out += values
        return out

    nan = float("nan")
    table = pa.table(
        {
            "int": pa.array(per_group(lambda g, i: g * 10 + i - 40), pa.int32()),
            "uint32": pa.array(per_group(lambda g, i: g * 600_000_000 + i), pa.uint32()),
            "uint64": pa.array(per_group(lambda g, i: g * 2**61 + i), pa.uint64()),
            "float": pa.array(per_group(lambda g, i: nan if g == 4 or i == 3 else g + i / 16), pa.float64()),
            "float32": pa.array(per_group(lambda g, i: -0.0 if g == 0 else g / 10), pa.float32()),
            "price": pa.array(per_group(lambda g, i: Decimal(g * 100 + i - 300) / 100), pa.decimal128(9, 2)),
            "wide": pa.array(per_group(lambda g, i: Decimal((g - 4) * 10**25 + i) / 10), pa.decimal128(38, 1)),
            "name": pa.array(per_group(lambda g, i: f"{chr(ord('a') + g)}{i:02}" if g < 6 else "é☃"[g - 6] * (i + 1))),
            "long": pa.array(per_group(lambda g, i: f"{long}{g}{i:02}")),
            "flag": pa.array(per_group(lambda g, i: g % 2 == 0), pa.bool_()),
            "date": pa.array(per_group(lambda g, i: g * 30 + i - 90), pa.date32()),
            "at_s": pa.array(per_group(lambda g, i: g * 1000 + i - 3000), pa.timestamp("s", tz="UTC")),
            "at_ns": pa.array(per_group(lambda g, i: g * 10**12 + i), pa.timestamp("ns")),
        }
    )
    pq.write_table(table, OUT / "pruning.parquet", row_group_size=size, write_statistics=True)


main()
