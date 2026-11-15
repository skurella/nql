"""Corpus runner for the optimizer prototypes.

`run(optimize, queries)` plans each query, optimizes it, executes both
plans and compares results exactly (`strict_equal`) and output types up to
alignment renaming. It reports per query: outcome, node counts, work (the
values the executor produces) and the optimizer's own statistics.
"""

from __future__ import annotations

import time
import traceback
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from typing import Any

from nql.catalog import SchemaCatalog
from nql.optimizer.core import OptExecutor, node_count, strict_equal, types_alpha_equal
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from tests import queries as corpus
from tests.catalog import build_catalog_alignments, build_test_catalog

CATALOG: SchemaCatalog = build_test_catalog(build_catalog_alignments())
_PARSER = Parser()


def corpus_queries() -> list[str]:
    out: list[str] = []
    for name in dir(corpus):
        value = getattr(corpus, name)
        if not name.isupper() or not isinstance(value, list):
            continue
        for item in value:
            if isinstance(item, tuple):
                out.extend(item)
            else:
                out.append(item)
    seen: set[str] = set()
    return [q for q in out if not (q in seen or seen.add(q))]


def plan(source: str) -> Any:
    node = _PARSER.parse(source)
    annotator = Annotator(CATALOG)
    annotator.annotate(node)
    return Builder(annotator).build(node)


def execute(root: Any) -> tuple[str, Any, int]:
    """('ok', value, work) or ('error', exception type name, work)."""
    executor = OptExecutor(CATALOG)
    try:
        return "ok", executor.execute(root), executor.work
    except (AssertionError, ZeroDivisionError) as e:
        return "error", type(e).__name__, executor.work


@dataclass
class QueryResult:
    source: str
    outcome: str  # same | value-mismatch | type-mismatch | error-removed | error-added | crash
    nodes_before: int = 0
    nodes_after: int = 0
    work_before: int = 0
    work_after: int = 0
    seconds: float = 0.0
    stats: dict[str, Any] = field(default_factory=dict)
    detail: str = ""


type Optimize = Callable[[Any], tuple[Any, dict[str, Any]]]


def run_one(optimize: Optimize, source: str) -> QueryResult:
    root = plan(source)
    before = execute(root)
    result = QueryResult(source, "same", nodes_before=node_count(root), work_before=before[2])
    start = time.perf_counter()
    try:
        optimized, stats = optimize(root)
    except Exception:  # noqa: BLE001 -- a spike harness reports every crash
        result.outcome = "crash"
        result.detail = traceback.format_exc(limit=6)
        return result
    result.seconds = time.perf_counter() - start
    result.stats = stats
    result.nodes_after = node_count(optimized)
    after = execute(optimized)
    result.work_after = after[2]
    if not types_alpha_equal(root.output_type, optimized.output_type):
        result.outcome = "type-mismatch"
    elif before[0] == "ok" and after[0] == "ok":
        if not strict_equal(before[1], after[1]):
            result.outcome = "value-mismatch"
            result.detail = f"{before[1]!r}\n!=\n{after[1]!r}"
    elif before[0] == "error" and after[0] == "ok":
        result.outcome = "error-removed"
    elif before[0] == "ok" and after[0] == "error":
        result.outcome = "error-added"
        result.detail = str(after[1])
    return result


def run(optimize: Optimize, sources: Iterable[str]) -> list[QueryResult]:
    return [run_one(optimize, s) for s in sources]


def summarize(name: str, results: list[QueryResult]) -> str:
    outcomes: dict[str, int] = {}
    for r in results:
        outcomes[r.outcome] = outcomes.get(r.outcome, 0) + 1
    ok = [r for r in results if r.outcome != "crash"]
    nb = sum(r.nodes_before for r in ok)
    na = sum(r.nodes_after for r in ok)
    wb = sum(r.work_before for r in ok)
    wa = sum(r.work_after for r in ok)
    secs = sum(r.seconds for r in ok)
    shrunk = sum(1 for r in ok if r.nodes_after < r.nodes_before)
    grew = sum(1 for r in ok if r.nodes_after > r.nodes_before)
    return (
        f"{name:<28} n={len(results):4d} {outcomes}  nodes {nb}->{na} "
        f"({100 * (na - nb) / max(nb, 1):+.1f}%, shrunk {shrunk}, grew {grew})  "
        f"work {wb}->{wa} ({100 * (wa - wb) / max(wb, 1):+.1f}%)  opt {secs * 1000:.0f} ms"
    )


def failures(results: list[QueryResult], limit: int = 10) -> str:
    bad = [r for r in results if r.outcome not in ("same", "error-removed")]
    return "\n".join(f"--- {r.outcome}: {r.source}\n{r.detail}" for r in bad[:limit])


def canonical_text(root: Any) -> str:
    """The plan as text, nodes in post-order and alignments named in order of
    appearance, so two plans equal up to alignment renaming print the same.
    Unlike format_lqp, it knows OuterFilterNode."""
    from nql.optimizer.core import children, kind, params, walk
    from nql.planner.lqp_format import TypeFormatter

    tf = TypeFormatter()
    ids: dict[int, int] = {}
    lines = []
    for node in walk(root):
        ids[id(node)] = len(ids)
        kids = " ".join(f"%{ids[id(c)]}" for c in children(node))
        ps = params(node) if kind(node) != "Scan" else (node.key,)
        lines.append(f"%{ids[id(node)]} = {kind(node)} {ps} {kids} : {tf.format(node.output_type)}")
    return "\n".join(lines)
