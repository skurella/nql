import json

from tools.export_corpus import CORPUS_PATH, export_json, export_text


def test_corpus_is_current() -> None:
    committed = CORPUS_PATH.read_text(encoding="utf-8")
    assert committed == export_text(), (
        "rust/corpus/corpus.json is out of date; from python/, run: "
        "uv run python tools/export_corpus.py"
    )


def test_layout_keeps_the_data() -> None:
    assert json.loads(export_text()) == export_json()
