"""Arrow values as the JSON form that `tests/common/mod.rs` gives NQL values."""

import json
import math
from decimal import Context, Decimal

import pyarrow as pa

PER_SECOND = {"s": 1, "ms": 1_000, "us": 1_000_000, "ns": 1_000_000_000}
DIGITS = {"s": 0, "ms": 3, "us": 6, "ns": 9}


def seconds(value, unit):
    sign = "-" if value < 0 else ""
    whole, fraction = divmod(abs(value), PER_SECOND[unit])
    tail = f".{fraction:0{DIGITS[unit]}}" if DIGITS[unit] else ""
    return f"{sign}{whole}{tail}"


def canonical(scalar):
    t = scalar.type
    if isinstance(t, pa.BaseExtensionType):
        if t.extension_name == "arrow.json":
            return None if not scalar.is_valid else json.loads(scalar.value.as_py())
        return canonical(scalar.value)
    if pa.types.is_dictionary(t):
        return canonical(scalar.value) if scalar.is_valid and scalar.value.is_valid else None
    if not scalar.is_valid:
        return None
    if pa.types.is_struct(t):
        return {f.name: canonical(scalar[f.name]) for f in t}
    if pa.types.is_map(t):
        entries = scalar.values
        return [
            {"key": canonical(entries.field(0)[i]), "value": canonical(entries.field(1)[i])}
            for i in range(len(entries))
        ]
    if hasattr(scalar, "values"):
        return [canonical(item) for item in scalar.values]
    if pa.types.is_decimal(t):
        value = scalar.as_py()
        short = value.normalize(Context(prec=100))
        if len(short.as_tuple().digits) + max(short.as_tuple().exponent, 0) > 38:
            return {"error": True}
        return format(short if short else Decimal(0), "f")
    if pa.types.is_floating(t):
        value = float(scalar.as_py())
        if math.isnan(value):
            return "nan"
        if math.isinf(value):
            return "inf" if value > 0 else "-inf"
        return value
    if pa.types.is_date32(t):
        return scalar.value
    if pa.types.is_date64(t):
        return scalar.value // 86_400_000
    if pa.types.is_timestamp(t):
        whole, fraction = divmod(scalar.value, PER_SECOND[t.unit])
        return [whole, fraction * (1_000_000_000 // PER_SECOND[t.unit])]
    if pa.types.is_time(t):
        whole, fraction = divmod(scalar.value, PER_SECOND[t.unit])
        text = f"{whole // 3600:02}:{whole // 60 % 60:02}:{whole % 60:02}"
        return text + (f".{fraction:0{DIGITS[t.unit]}}" if DIGITS[t.unit] else "")
    if pa.types.is_duration(t):
        text = seconds(scalar.value, t.unit)
        return f"-PT{text[1:]}S" if text.startswith("-") else f"PT{text}S"
    if t == pa.month_day_nano_interval():
        months, days, nanos = scalar.as_py()
        return f"P{months}M{days}DT{seconds(nanos, 'ns')}S"
    value = scalar.as_py()
    if isinstance(value, bytes):
        return {"hex": value.hex()}
    return value


def rows(table):
    columns = [table.column(i).combine_chunks() for i in range(table.num_columns)]
    return [
        {name: canonical(column[r]) for name, column in zip(table.column_names, columns)}
        for r in range(table.num_rows)
    ]


def dump(table, path):
    with open(path, "w") as out:
        out.write("[\n")
        out.write(",\n".join(json.dumps(row, ensure_ascii=False, separators=(",", ":")) for row in rows(table)))
        out.write("\n]\n")
