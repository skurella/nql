import importlib
import sys
from pathlib import Path
from typing import Any


def test_committed_corpus_is_current() -> None:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
    export_corpus: Any = importlib.import_module("export_corpus")
    committed = export_corpus.CORPUS_PATH.read_text(encoding="utf-8")
    assert committed == export_corpus.corpus_text(), (
        "run `uv run python tools/export_corpus.py` from python/"
    )


def test_order_lists_every_family_and_equivalence_once() -> None:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
    export_corpus: Any = importlib.import_module("export_corpus")
    corpus = export_corpus.build_corpus()
    names = [family["name"] for family in corpus["families"]] + list(corpus["equivalences"])
    assert sorted(corpus["order"]) == sorted(names)
    assert len(set(corpus["order"])) == len(corpus["order"])
