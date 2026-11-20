from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.planner import ast, lqp
from nql.planner.build_observer import BuildObserver
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.planner.scope import Scope
from nql.tooling.build_trace import build_trace
from nql.tooling.plan_graph import lqp_graph
from tests.tooling.test_plan_graph import ALL_QUERIES


@pytest.mark.parametrize("source", ALL_QUERIES)
def test_trace_follows_the_plan(source: str, parser: Parser, catalog: SchemaCatalog) -> None:
    """Recording builds the same plan, every plan node is revealed exactly
    once, and every `enter` has its `exit`."""
    trace = build_trace(parser.parse(source), catalog)
    builder = Builder(catalog)
    root = builder.build(parser.parse(source))
    assert trace["plan"] == lqp_graph(root, source_span=builder.source_span)
    revealed = [node for step in trace["steps"] for node in step["reveal"]]
    assert sorted(revealed) == [node["id"] for node in trace["plan"]["nodes"]]
    depth = 0
    for step in trace["steps"]:
        depth += {"enter": 1, "exit": -1}.get(step["kind"], 0)
        assert depth >= 0
    assert depth == 0


def _describe(source: str, trace: dict[str, Any]) -> str:
    """One line per step: kind, the query text it covers, the plan node, the
    frame a lookup matched, what it reveals, then the scope innermost last."""
    lines: list[str] = []
    for step in trace["steps"]:
        span = step.get("span")
        text = repr(source[span["start"] : span["end"]]) if span else ""
        head = " ".join(
            part
            for part in (
                step["kind"],
                step.get("ast_kind", ""),
                step.get("name", "") if step["kind"] == "bind" else "",
                text,
                f"-> %{step['node']}" if "node" in step else "",
                f"in frame {step['frame']}" if step["kind"] == "lookup" else "",
                f"reveal {step['reveal']}" if step["reveal"] else "",
            )
            if part
        )
        frames: list[str] = []
        for frame in step["scope"]:
            bound = frame.get("entries", frame.get("accesses", []))
            names = ", ".join(f"{entry['name']}=%{entry['node']}" for entry in bound)
            binder = f" {frame['bound_name']}=%{frame['input']}" if "bound_name" in frame else ""
            # A node the plan does not reach prints as `%None`.
            kind = "output" if frame.get("output") else frame["kind"]
            frames.append(f"{kind}#{frame['id']}{binder}{{{names}}}")
        lines.append(f"{head}  [{' | '.join(frames)}]")
    return "\n".join(lines) + "\n"


@pytest.mark.parametrize(
    "source",
    [
        "{price: 79.0, qty: 2, total: price * qty}",
        "courses.{t: title, x: lectures.{course: t, tag: 1}}",
        "students[cohort >= 2023].{name}",
        "students | {a: it.name}",
        "group(results, by: {student_name})",
        "group(students.{cohort}, by: {*})",
        # The default `by:` is not reported: its key appears with the call.
        "group(results)",
        # The scan of `students` and the access of `lectures` are not in the plan.
        "students | 1",
        "courses.{x: lectures | title}",
        "{x: 1}.{a: x}",
        # A struct literal's body right above a value projection's input frame.
        "courses.({t: title})",
    ],
)
def test_trace(source: str, parser: Parser, catalog: SchemaCatalog, snapshot: Any) -> None:
    assert _describe(source, build_trace(parser.parse(source), catalog)) == snapshot


class _Lookups(BuildObserver):
    def __init__(self) -> None:
        self.lookups: list[tuple[str, int | None, lqp.LQPNode | None]] = []

    def lookup(
        self,
        node: ast.NameRef,
        scope: Scope,
        frame_index: int | None,
        stored: lqp.LQPNode | None,
    ) -> None:
        self.lookups.append((node.name, frame_index, stored))


def test_observer_is_told_of_a_failed_lookup(parser: Parser, catalog: SchemaCatalog) -> None:
    # `x` is not a field of the second projection's input, `{a: x}`.
    observer = _Lookups()
    with pytest.raises(AnnotationError):
        Builder(catalog, observer=observer).build(parser.parse("{x: 1}.{a: x}.{b: x}"))
    assert [(name, index) for name, index, _ in observer.lookups] == [("x", 1), ("x", None)]
    assert observer.lookups[-1][2] is None
