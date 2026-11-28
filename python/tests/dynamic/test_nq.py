"""The `nq` command line tool."""

import json
from pathlib import Path

import pytest

from nql.cli.nq import main
from tests.dynamic_catalog import EVENTS


@pytest.fixture
def events_file(tmp_path: Path) -> str:
    path = tmp_path / "events.json"
    path.write_text(json.dumps(EVENTS))
    return str(path)


def _nq(capsys: pytest.CaptureFixture[str], *argv: str) -> tuple[int, str, str]:
    status = main(list(argv))
    captured = capsys.readouterr()
    return status, captured.out, captured.err


def test_an_array_is_a_list(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    assert _nq(capsys, "--json", events_file, "-c", "it.user.name") == (
        0,
        '["Ann","Bob",null,"Cy"]\n',
        "",
    )
    status, out, _ = _nq(capsys, "--json", events_file, "--type", "it")
    assert (status, out) == (0, "dynamic @ (A,)\n")
    status, out, _ = _nq(capsys, "--json", events_file, "count(it)")
    assert (status, out) == (0, "4\n")


def test_an_object_is_one_dynamic_value(capsys: pytest.CaptureFixture[str], tmp_path: Path) -> None:
    path = tmp_path / "doc.json"
    path.write_text(json.dumps({"events": EVENTS}))
    status, out, _ = _nq(capsys, "--json", str(path), "-c", "events.user.name")
    assert (status, out) == (0, '["Ann","Bob",null,"Cy"]\n')
    status, out, _ = _nq(capsys, "--json", str(path), "--type", "events.user.name")
    assert (status, out) == (0, "dynamic?\n")


def test_raw(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    status, out, _ = _nq(capsys, "--json", events_file, "-r", 'it.(user.name::?text ?? "-")')
    assert (status, out) == (0, "Ann\nBob\n-\nCy\n")


def test_pretty_by_default(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    status, out, _ = _nq(capsys, "--json", events_file, "{n: count(doc)}")
    assert (status, out) == (0, '{\n  "n": 4\n}\n')


def test_jsonl(capsys: pytest.CaptureFixture[str], tmp_path: Path) -> None:
    path = tmp_path / "events.jsonl"
    path.write_text("".join(json.dumps(event) + "\n" for event in EVENTS) + "\n")
    status, out, _ = _nq(capsys, "--jsonl", str(path), "-c", "it[id::int > 2].id")
    assert (status, out) == (0, "[3,4]\n")


def test_stdin(capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch) -> None:
    import io

    monkeypatch.setattr("sys.stdin", io.StringIO(json.dumps({"a": {"b": 2}})))
    status, out, _ = _nq(capsys, "a.b::int * 10")
    assert (status, out) == (0, "20\n")


def test_args(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    status, out, _ = _nq(
        capsys,
        "--json",
        events_file,
        "--arg",
        "who",
        "Bob",
        "--argjson",
        "min",
        "2",
        "-c",
        'it[(user.name::?text ?? "") = who::text and id::int >= min::int].id',
    )
    assert (status, out) == (0, "[2]\n")


def test_type_and_plan(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    status, out, _ = _nq(capsys, "--json", events_file, "--type", "it.(id::int)")
    assert (status, out) == (0, "int @ (A,)\n")
    status, out, _ = _nq(capsys, "--json", events_file, "--plan", "it.user")
    assert (status, out) == (
        0,
        "%0 = scan '$input' : dynamic @ (A,)\n"
        '%1 = dynamic_field_access %0 "user" : dynamic? @ (A,)\n',
    )


def test_query_error(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    status, out, err = _nq(capsys, "--json", events_file, "it.(id + 1)")
    assert (status, out) == (3, "")
    assert err.startswith("nq: operator '+' takes no dynamic operand")
    assert "^^^^^^" in err


def test_execution_error(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    status, out, err = _nq(capsys, "--json", events_file, "it.(user.age::int)")
    assert (status, out, err) == (5, "", "nq: cannot cast null to int\n")


def test_bad_input(capsys: pytest.CaptureFixture[str], tmp_path: Path) -> None:
    path = tmp_path / "bad.json"
    path.write_text("{")
    with pytest.raises(SystemExit) as exit_info:
        main(["--json", str(path), "it"])
    assert exit_info.value.code == 2
    assert "is not JSON" in capsys.readouterr().err


@pytest.mark.parametrize("name", ["it", "doc", "a b", "$input"])
def test_arg_names(capsys: pytest.CaptureFixture[str], events_file: str, name: str) -> None:
    with pytest.raises(SystemExit) as exit_info:
        main(["--json", events_file, "--arg", name, "2", "it"])
    assert exit_info.value.code == 2
    assert "cannot bind" in capsys.readouterr().err


def test_non_json_constants(capsys: pytest.CaptureFixture[str], tmp_path: Path) -> None:
    path = tmp_path / "nan.json"
    path.write_text("[NaN, Infinity]")
    with pytest.raises(SystemExit):
        main(["--json", str(path), "it"])
    assert "NaN is not a JSON value" in capsys.readouterr().err


def test_jsonl_null_lines(capsys: pytest.CaptureFixture[str], tmp_path: Path) -> None:
    path = tmp_path / "rows.jsonl"
    path.write_text('{"a": 1}\nnull\n{"a": 2}\n')
    assert _nq(capsys, "--jsonl", str(path), "-c", "it.(a::?int)") == (0, "[1,null,2]\n", "")
    assert _nq(capsys, "--jsonl", str(path), "--type", "it") == (0, "dynamic? @ (A,)\n", "")


@pytest.mark.parametrize(
    ("document", "query"),
    [
        ('{"a": "' + "1" * 5000 + '"}', "a::?int"),
        ('{"a": 1' + "0" * 400 + "}", "a::?float"),
        ('{"a": "1e999"}', "a::?float"),
    ],
)
def test_numbers_too_large_do_not_convert(
    capsys: pytest.CaptureFixture[str], tmp_path: Path, document: str, query: str
) -> None:
    path = tmp_path / "big.json"
    path.write_text(document)
    assert _nq(capsys, "--json", str(path), query) == (0, "null\n", "")


def test_infinity_is_not_json(capsys: pytest.CaptureFixture[str], tmp_path: Path) -> None:
    path = tmp_path / "inf.json"
    path.write_text('{"a": 1e999}')
    with pytest.raises(SystemExit):
        main(["--json", str(path), "it"])
    assert "is too large" in capsys.readouterr().err


def test_result_too_large(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    query = "{a: 1e300::int}.{b: a * a}.{c: b * b}.{d: c * c}.{e: d * d}.e"
    status, out, err = _nq(capsys, "--json", events_file, query)
    assert (status, out) == (5, "")
    assert err.startswith("nq: the result is not JSON")


def test_args_once_and_not_keywords(capsys: pytest.CaptureFixture[str], events_file: str) -> None:
    with pytest.raises(SystemExit):
        main(["--json", events_file, "--arg", "x", "1", "--argjson", "x", "2", "it"])
    assert "twice" in capsys.readouterr().err
    with pytest.raises(SystemExit):
        main(["--json", events_file, "--arg", "true", "1", "it"])
    assert "keyword" in capsys.readouterr().err


@pytest.mark.parametrize(
    ("query", "expected"),
    [
        # A step after a field binds each field value's elements, through
        # every array level, as on a typed path.
        ("x.t.{e: it}", '[[[{"e":1},{"e":2}],[{"e":3}]],[[{"e":4}]]]'),
        ("x.(t.{e: it})", '[[[{"e":1},{"e":2}],[{"e":3}]],[[{"e":4}]]]'),
        ("x.(y => y.t.{e: it})", '[[[{"e":1},{"e":2}],[{"e":3}]],[[{"e":4}]]]'),
        # In parentheses, it binds the elements of the whole path.
        ("(x.t).{e: it}", '[{"e":[[1,2],[3]]},{"e":[[4]]}]'),
        # A sibling holding a field read names a value; it is not a field
        # read itself.
        ("x.{a: t, b: a.{e: it}}.b", '[[{"e":[1,2]},{"e":[3]}],[{"e":[4]}]]'),
        # So does a pipe's bound value: the pipe binds it as a whole.
        ("x.(t | it.{e: it})", '[[{"e":[1,2]},{"e":[3]}],[{"e":[4]}]]'),
    ],
)
def test_arrays_of_arrays(
    capsys: pytest.CaptureFixture[str], tmp_path: Path, query: str, expected: str
) -> None:
    path = tmp_path / "nested.json"
    path.write_text('{"x": [[{"t": [1, 2]}, {"t": [3]}], [{"t": [4]}]]}')
    assert _nq(capsys, "--json", str(path), "-c", query) == (0, expected + "\n", "")
