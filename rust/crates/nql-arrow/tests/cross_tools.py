"""Reads the files the ignored test `other_tools_read_what_we_write` wrote, with
pyarrow and duckdb, and compares their rows with the rows that were written.

    python tests/cross_tools.py DIRECTORY
"""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))

import duckdb
import pyarrow.feather as feather
import pyarrow.parquet as pq

from canonical import rows


def differences(ours, theirs, at, tool, lost):
    """The places where `theirs` is not `ours`."""
    if isinstance(ours, dict) and isinstance(theirs, dict) and ours.keys() == theirs.keys():
        for key in ours:
            yield from differences(ours[key], theirs[key], f"{at}.{key}", tool, lost)
    elif isinstance(ours, list) and isinstance(theirs, list) and len(ours) == len(theirs):
        if tool == "duckdb" and "_ns" in at and len(ours) == 2 and isinstance(ours[0], int):
            # duckdb keeps microseconds of a zoned timestamp.
            if ours[0] == theirs[0] and abs(ours[1] - theirs[1]) < 1000:
                if ours[1] != theirs[1]:
                    lost.append(at)
                return
        for i, (a, b) in enumerate(zip(ours, theirs)):
            yield from differences(a, b, f"{at}[{i}]", tool, lost)
    elif isinstance(ours, str) and type(theirs) is int and ours == str(theirs):
        return
    elif ours != theirs:
        yield f"{at}: we wrote {ours!r}, {tool} read {theirs!r}"


def read(path, tool):
    if tool == "duckdb":
        relation = duckdb.sql("select * from read_parquet(?)", params=[str(path)])
        table = relation.to_arrow_table()
    elif path.suffix == ".parquet":
        table = pq.read_table(path)
    else:
        table = feather.read_table(path)
    out = rows(table)
    # duckdb gives JSON as its text.
    if tool == "duckdb":
        for row in out:
            if isinstance(row.get("any"), str):
                row["any"] = json.loads(row["any"])
    return out


def main(directory):
    failed = False
    files = sorted(pathlib.Path(directory).glob("*.parquet")) + sorted(
        pathlib.Path(directory).glob("*.arrow")
    )
    assert files, directory
    for path in files:
        expected = json.loads(path.with_suffix(path.suffix + ".json").read_text())
        # duckdb reads Arrow files only through an extension it downloads.
        for tool in ["pyarrow", "duckdb"] if path.suffix == ".parquet" else ["pyarrow"]:
            try:
                got = read(path, tool)
            except Exception as error:
                print(f"{path.name} {tool}: {type(error).__name__}: {error}")
                failed = True
                continue
            lost = []
            found = list(differences(expected, got, "rows", tool, lost))
            note = f", {len(lost)} timestamps cut to microseconds" if lost else ""
            print(f"{path.name} {tool}: {len(got)} rows, {len(found)} differences{note}")
            for line in found[:8]:
                print("   ", line)
            failed |= bool(found)
    sys.exit(failed)


main(sys.argv[1])
