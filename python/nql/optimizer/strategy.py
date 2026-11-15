"""Approach B, continued: term-rewriting strategies over the hash-consed DAG.

A strategy maps a node to a node, or fails (None). Rule sets and traversals
are combinators (Stratego's): `Rules`, `Seq`, `Choice`, `Try`, `Repeat`,
`All`, `One`, and the derived `bottom_up`, `top_down`, `innermost`,
`outermost`. A strategy is a function of the node alone, so on a DAG each
(strategy, node) pair is evaluated once (`Ctx.memo`); without that a
traversal visits a shared node once per path to it.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Any

from nql.optimizer.core import Node, children
from nql.optimizer.pattern import DagAccess, DagConstructors, Rule, apply_rule


@dataclass
class Ctx:
    mk: DagConstructors
    access: DagAccess = field(default_factory=DagAccess)
    memo: dict[tuple[int, int], Node | None] = field(default_factory=dict)
    fired: dict[str, int] = field(default_factory=dict)
    attempts: int = 0
    trace: list[tuple[str, dict[str, Any], Node, Node]] | None = None
    depth: int = 0


class Strategy:
    def __call__(self, node: Node, ctx: Ctx) -> Node | None:
        key = (id(self), id(node))
        if key in ctx.memo:
            return ctx.memo[key]
        ctx.depth += 1
        assert ctx.depth < 400, "strategy recursion too deep"
        try:
            result = self.apply(node, ctx)
        finally:
            ctx.depth -= 1
        ctx.memo[key] = result
        return result

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        raise NotImplementedError


class Id(Strategy):
    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        return node

    def __repr__(self) -> str:
        return "id"


class Rules(Strategy):
    """One rewrite step at the node: the first rule (in order) that
    matches, passes its guard and builds a replacement."""

    def __init__(self, rules: Sequence[Rule], name: str = "") -> None:
        self.rules = list(rules)
        self.name = name

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        for rule in self.rules:
            ctx.attempts += 1
            for m, result in apply_rule(rule, node, ctx.access, ctx.mk):
                if result is node:
                    continue
                ctx.fired[rule.name] = ctx.fired.get(rule.name, 0) + 1
                if ctx.trace is not None:
                    bindings = {k: v for k, v in m.env.items() if k != "self"}
                    ctx.trace.append((rule.name, bindings, node, result))
                return result
        return None

    def __repr__(self) -> str:
        return self.name or f"rules({len(self.rules)})"


class Seq(Strategy):
    def __init__(self, *steps: Strategy) -> None:
        self.steps = steps

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        for step in self.steps:
            result = step(node, ctx)
            if result is None:
                return None
            node = result
        return node

    def __repr__(self) -> str:
        return "(" + "; ".join(map(repr, self.steps)) + ")"


class Choice(Strategy):
    def __init__(self, *options: Strategy) -> None:
        self.options = options

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        for option in self.options:
            result = option(node, ctx)
            if result is not None:
                return result
        return None

    def __repr__(self) -> str:
        return "(" + " <+ ".join(map(repr, self.options)) + ")"


class Lazy(Strategy):
    """A forward reference, for recursive strategies."""

    def __init__(self) -> None:
        self.target: Strategy | None = None

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        assert self.target is not None
        return self.target(node, ctx)

    def __repr__(self) -> str:
        return "<rec>"


class All(Strategy):
    """Apply to every child; fail if any child fails."""

    def __init__(self, s: Strategy) -> None:
        self.s = s

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        kids = children(node)
        new = []
        for kid in kids:
            result = self.s(kid, ctx)
            if result is None:
                return None
            new.append(result)
        if all(n is k for n, k in zip(new, kids, strict=True)):
            return node
        return ctx.mk.rebuild(node, tuple(new))

    def __repr__(self) -> str:
        return f"all({self.s!r})"


class One(Strategy):
    """Apply to the first child where it succeeds."""

    def __init__(self, s: Strategy) -> None:
        self.s = s

    def apply(self, node: Node, ctx: Ctx) -> Node | None:
        kids = children(node)
        for i, kid in enumerate(kids):
            result = self.s(kid, ctx)
            if result is not None:
                new = (*kids[:i], result, *kids[i + 1 :])
                return ctx.mk.rebuild(node, new)
        return None

    def __repr__(self) -> str:
        return f"one({self.s!r})"


def try_(s: Strategy) -> Strategy:
    return Choice(s, Id())


def repeat(s: Strategy) -> Strategy:
    rec = Lazy()
    rec.target = try_(Seq(s, rec))
    return rec


def bottom_up(s: Strategy) -> Strategy:
    rec = Lazy()
    rec.target = Seq(All(rec), s)
    return rec


def top_down(s: Strategy) -> Strategy:
    rec = Lazy()
    rec.target = Seq(s, All(rec))
    return rec


def innermost(s: Strategy) -> Strategy:
    """Normalize children first, then rewrite the node and normalize the
    result again: every node built is normalized before its parent sees it
    (the strategy form of A2's normalizing constructors)."""
    rec = Lazy()
    rec.target = bottom_up(try_(Seq(s, rec)))
    return rec


def once_top_down(s: Strategy) -> Strategy:
    rec = Lazy()
    rec.target = Choice(s, One(rec))
    return rec


def outermost(s: Strategy) -> Strategy:
    """Rewrite the outermost redex, rebuild, repeat from the root. Each step
    rebuilds only the path to the redex."""

    step = once_top_down(s)

    class _Outermost(Strategy):
        def apply(self, node: Node, ctx: Ctx) -> Node | None:
            for _ in range(10_000):
                result = step(node, ctx)
                if result is None:
                    return node
                node = result
            raise AssertionError("outermost did not terminate")

        def __repr__(self) -> str:
            return f"outermost({s!r})"

    return _Outermost()


def fixpoint(s: Strategy) -> Strategy:
    """Apply `s` to the root until it returns the root unchanged."""

    class _Fixpoint(Strategy):
        def apply(self, node: Node, ctx: Ctx) -> Node | None:
            for _ in range(1000):
                result = s(node, ctx)
                if result is None or result is node:
                    return node
                node = result
            raise AssertionError("fixpoint not reached")

        def __repr__(self) -> str:
            return f"fixpoint({s!r})"

    return _Fixpoint()


def run(strategy: Strategy, root: Node, trace: bool = False) -> tuple[Node, Ctx]:
    ctx = Ctx(DagConstructors())
    if trace:
        ctx.trace = []
    root = ctx.mk.import_plan(root)
    result = strategy(root, ctx)
    assert result is not None, "strategy failed at the root"
    return result, ctx
