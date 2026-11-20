"""Records how a `Builder` builds a query, step by step, for the explainer."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Literal, assert_never

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.planner.build_observer import BuildObserver
from nql.planner.lqp_builder import Builder
from nql.planner.scope import BodyFrame, Frame, InputFrame, PipeFrame, SchemaFrame, Scope
from nql.span import Span
from nql.tooling.plan_graph import lqp_graph
from nql.types import StructType


@dataclass(frozen=True)
class _FrameSnapshot:
    """A frame as it was at one step. Frames grow in place, so what it held
    then is copied: a body frame's entries, an input frame's field accesses
    made so far."""

    frame: Frame
    entries: tuple[tuple[str, lqp.LQPNode], ...]


@dataclass(frozen=True)
class _Step:
    kind: Literal["enter", "exit", "bind", "lookup"]
    scope: tuple[_FrameSnapshot, ...]
    ast_kind: str | None = None
    span: Span | None = None
    name: str | None = None
    node: lqp.LQPNode | None = None
    frame_index: int | None = None


def _snapshot(frame: Frame) -> _FrameSnapshot:
    # Reads the frame's attributes only: `lookup` or `field_access` would make
    # scans or field accesses the walk has not made.
    match frame:
        case BodyFrame(entries=entries):
            return _FrameSnapshot(frame, tuple(entries))
        case InputFrame(field_accesses=accesses):
            return _FrameSnapshot(frame, tuple(accesses.items()))
        case PipeFrame() | SchemaFrame():
            return _FrameSnapshot(frame, ())
        case _:
            assert_never(frame)


class _Recorder(BuildObserver):
    def __init__(self) -> None:
        self.steps: list[_Step] = []

    def _scope(self, scope: Scope) -> tuple[_FrameSnapshot, ...]:
        return tuple(_snapshot(frame) for frame in scope)

    def enter(self, node: ast.Node, span: Span, scope: Scope) -> None:
        self.steps.append(
            _Step("enter", self._scope(scope), ast_kind=type(node).__name__, span=span)
        )

    def exit(self, node: ast.Node, span: Span, scope: Scope, result: lqp.LQPNode) -> None:
        self.steps.append(
            _Step("exit", self._scope(scope), ast_kind=type(node).__name__, span=span, node=result)
        )

    def bind(self, scope: Scope, name: str, span: Span, value: lqp.LQPNode) -> None:
        self.steps.append(_Step("bind", self._scope(scope), span=span, name=name, node=value))

    def lookup(
        self,
        node: ast.NameRef,
        scope: Scope,
        frame_index: int | None,
        stored: lqp.LQPNode | None,
    ) -> None:
        self.steps.append(
            _Step(
                "lookup",
                self._scope(scope),
                span=node.span,
                name=node.name,
                node=stored,
                frame_index=frame_index,
            )
        )


def build_trace(query: ast.Expression, catalog: SchemaCatalog) -> dict[str, Any]:
    """The steps `Builder` takes to build `query`, as JSON, with the plan they
    build. Raises `AnnotationError` as `Builder.build` does.

    `plan` is `lqp_graph` of the result, and every node in a step is named by
    its id there; a node the plan does not reach has id null (a lookup, a
    frame's input or a frame entry can be one: in `students | 1` the scan is
    the pipe frame's input but not in the plan). Each step carries the scope
    as it was then, innermost frame last, each frame with an `id` that is the
    same in every step; a lookup names the frame it matched by that `id`, as
    `frame`. A body frame is a struct literal's body, or with `output` true
    the output frame of a projection or `group`'s `by:`. `reveal` lists the
    plan nodes first reachable from the step's node, producers first."""
    recorder = _Recorder()
    builder = Builder(catalog, observer=recorder)
    root = builder.build(query)
    ids: dict[int, int] = {}
    plan = lqp_graph(root, source_span=builder.source_span, node_ids=ids)
    frame_ids: dict[int, int] = {}
    # The step each frame is first in. A projection pushes its input frame and
    # output frame together, so both are first in the same step; a struct
    # literal's body is first in a later step than any frame below it.
    first_step: dict[int, int] = {}
    seen: set[int] = set()

    def node_id(node: lqp.LQPNode) -> int | None:
        return ids.get(id(node))

    def reveal(node: lqp.LQPNode, out: list[int]) -> None:
        if id(node) in seen:
            return
        seen.add(id(node))
        for slot in lqp.slots(node):
            reveal(slot.child, out)
        if id(node) in ids:
            out.append(ids[id(node)])

    def entries(snapshot: _FrameSnapshot) -> list[dict[str, Any]]:
        return [{"name": name, "node": node_id(node)} for name, node in snapshot.entries]

    def is_output_frame(scope: tuple[_FrameSnapshot, ...], index: int) -> bool:
        below = scope[index - 1].frame if index > 0 else None
        return isinstance(below, InputFrame) and (
            first_step[id(below)] == first_step[id(scope[index].frame)]
        )

    def frame_json(scope: tuple[_FrameSnapshot, ...], index: int) -> dict[str, Any]:
        snapshot = scope[index]
        frame = snapshot.frame
        frame_id = frame_ids[id(frame)]
        match frame:
            case SchemaFrame():
                return {"id": frame_id, "kind": "schema"}
            case BodyFrame():
                return {
                    "id": frame_id,
                    "kind": "body",
                    "output": is_output_frame(scope, index),
                    "entries": entries(snapshot),
                }
            case InputFrame(input_lqp=input_lqp, bound_name=bound_name):
                element = input_lqp.output_type.element
                fields = (
                    [field.name for field in element.fields]
                    if isinstance(element, StructType)
                    else []
                )
                return {
                    "id": frame_id,
                    "kind": "input",
                    "bound_name": bound_name,
                    "input": node_id(input_lqp),
                    "fields": fields,
                    "accesses": entries(snapshot),
                }
            case PipeFrame(input_lqp=input_lqp, bound_name=bound_name):
                return {
                    "id": frame_id,
                    "kind": "pipe",
                    "bound_name": bound_name,
                    "input": node_id(input_lqp),
                }
            case _:
                assert_never(frame)

    def step_json(step_index: int, step: _Step) -> dict[str, Any]:
        for snapshot in step.scope:
            frame_ids.setdefault(id(snapshot.frame), len(frame_ids))
            first_step.setdefault(id(snapshot.frame), step_index)
        revealed: list[int] = []
        if step.node is not None:
            reveal(step.node, revealed)
        out: dict[str, Any] = {"kind": step.kind}
        if step.ast_kind is not None:
            out["ast_kind"] = step.ast_kind
        if step.span is not None:
            out["span"] = {"start": step.span.start, "end": step.span.end}
        if step.name is not None:
            out["name"] = step.name
        if step.kind != "enter":
            out["node"] = None if step.node is None else node_id(step.node)
        scope = [frame_json(step.scope, index) for index in range(len(step.scope))]
        if step.kind == "lookup":
            out["frame"] = None if step.frame_index is None else scope[step.frame_index]["id"]
        out["scope"] = scope
        out["reveal"] = revealed
        return out

    return {
        "plan": plan,
        "steps": [step_json(index, step) for index, step in enumerate(recorder.steps)],
    }
