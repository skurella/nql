"""Approach A: hand-written rules, two drivers.

A1 `optimize_passes`: sweep the DAG bottom-up once per round, at each node
apply rules until none fires, repeat rounds until the root is unchanged.
Rule groups can be run as separate passes in a fixed order.

A2 `NormalizingInterner`: apply the rules inside the smart constructors, so
every node is in normal form when it is built: a node's children were
normalized when they were built, and the rule's replacement is built through
the same constructors. Optimizing a plan is importing it (rebuilding it
bottom-up) through a normalizing interner.
"""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from nql.optimizer.core import Interner, Node, children, transform_bottom_up
from nql.optimizer.rules_py import ALL_RULES, Rule


class Stats:
    def __init__(self) -> None:
        self.fired: dict[str, int] = {}
        self.attempts = 0
        self.rounds = 0
        self.trace: list[tuple[str, Node, Node]] = []
        self.keep_trace = False

    def record(self, rule: Rule, before: Node, after: Node) -> None:
        self.fired[rule.__name__] = self.fired.get(rule.__name__, 0) + 1
        if self.keep_trace:
            self.trace.append((rule.__name__, before, after))

    def as_dict(self) -> dict[str, Any]:
        return {"rounds": self.rounds, "attempts": self.attempts, "fired": dict(self.fired)}


class ForwardingInterner(Interner):
    """Remembers every rewrite `x -> y` and returns y whenever x is built
    again. Without it, a sweep can mix a node a rule rewrote with a copy of
    the old node another rule built later in the same sweep; when the
    rewrite changed a minted alignment (`Filter(x, true) -> x`), the two
    disagree and a parent's invariant fails."""

    def __init__(self, share: bool = True, forward: bool = True) -> None:
        super().__init__(share=share)
        self.forwarding = forward
        self.forward: dict[int, Node] = {}

    def _intern(self, node: Node) -> Node:
        node = super()._intern(node)
        while id(node) in self.forward:
            node = self.forward[id(node)]
        return node


def _apply_until_stuck(node: Node, rules: Sequence[Rule], mk: Interner, stats: Stats) -> Node:
    for _ in range(1000):
        for rule in rules:
            stats.attempts += 1
            result = rule(node, mk)
            if result is not None and result is not node:
                stats.record(rule, node, result)
                if isinstance(mk, ForwardingInterner) and mk.forwarding:
                    mk.forward[id(node)] = result
                node = result
                break
        else:
            return node
    raise AssertionError("rules did not terminate at one node")


def optimize_passes(
    root: Node,
    passes: Sequence[Sequence[Rule]] = (ALL_RULES,),
    max_rounds: int = 100,
    share: bool = True,
    forward: bool = True,
) -> tuple[Node, dict[str, Any]]:
    mk = ForwardingInterner(share=share, forward=forward)
    stats = Stats()
    root = mk.import_plan(root)
    for rules in passes:
        for _ in range(max_rounds):
            stats.rounds += 1
            new_root = transform_bottom_up(
                root, lambda old, kids: _apply_until_stuck(mk.rebuild(old, kids), rules, mk, stats)
            )
            if new_root is root:
                break
            root = new_root
        else:
            raise AssertionError("passes did not reach a fixpoint")
    return root, stats.as_dict()


class NormalizingInterner(Interner):
    """Every constructor returns the normal form of the node it builds."""

    def __init__(self, rules: Sequence[Rule] = ALL_RULES, share: bool = True) -> None:
        super().__init__(share=share)
        self.rules = rules
        self.stats = Stats()
        self._depth = 0
        self._normal: dict[int, Node] = {}

    def _intern(self, node: Node) -> Node:
        node = super()._intern(node)
        if id(node) in self._normal:
            return self._normal[id(node)]
        self._depth += 1
        assert self._depth < 200, "normalization does not terminate"
        try:
            for rule in self.rules:
                self.stats.attempts += 1
                result = rule(node, self)
                if result is not None and result is not node:
                    self.stats.record(rule, node, result)
                    # `result` was built by this interner, so it is normal.
                    self._normal[id(node)] = result
                    return result
            self._normal[id(node)] = node
            return node
        finally:
            self._depth -= 1


def optimize_normalizing(
    root: Node, rules: Sequence[Rule] = ALL_RULES
) -> tuple[Node, dict[str, Any]]:
    mk = NormalizingInterner(rules)
    result = mk.import_plan(root)
    # Sanity: a second import changes nothing.
    assert mk.import_plan(result) is result, "normal form is not a fixpoint"
    return result, mk.stats.as_dict()


__all__ = ["children", "optimize_normalizing", "optimize_passes"]


def _replace(mk: Interner, root: Node, old: Node, new: Node) -> Node:
    """`root` with `old` replaced by `new` and every node above it rebuilt
    (types re-inferred); nodes not above `old` are kept as they are."""

    def fn(node: Node, kids: tuple[Node, ...]) -> Node:
        if node is old:
            return new
        if all(k is c for k, c in zip(kids, children(node), strict=True)):
            return node
        return mk.rebuild(node, kids)

    return transform_bottom_up(root, fn)


def optimize_worklist(root: Node, rules: Sequence[Rule] = ALL_RULES) -> tuple[Node, dict[str, Any]]:
    """A3: a worklist driver (MLIR's greedy driver without in-place
    mutation). Pop a node; if a rule rewrites it, replace it everywhere by
    rebuilding the cone above it, and push the nodes that rebuild created."""
    from collections import deque

    from nql.optimizer.core import walk

    mk = Interner()
    stats = Stats()
    root = mk.import_plan(root)
    live = {id(n) for n in walk(root)}
    worklist = deque(walk(root))
    while worklist:
        node = worklist.popleft()
        if id(node) not in live:
            continue
        for rule in rules:
            stats.attempts += 1
            result = rule(node, mk)
            if result is not None and result is not node:
                stats.record(rule, node, result)
                stats.rounds += 1
                root = _replace(mk, root, node, result)
                new_nodes = [n for n in walk(root) if id(n) not in live]
                live = {id(n) for n in walk(root)}
                worklist.extend(new_nodes)
                break
    return root, stats.as_dict()


class VerifyingInterner(NormalizingInterner):
    """Checks every rule firing on the spot: the matched node and its
    replacement evaluate to the same value (or the replacement fails where
    the original fails). Attributes a wrong rewrite to the rule and node,
    not to the query."""

    def __init__(self, catalog: Any, rules: Sequence[Rule] = ALL_RULES) -> None:
        super().__init__(rules)
        self.catalog = catalog
        self.failures: list[tuple[str, str]] = []
        self.checked = 0

    def _intern(self, node: Node) -> Node:
        before_fired = dict(self.stats.fired)
        result = super()._intern(node)
        if result is not node and self.stats.fired != before_fired:
            from nql.optimizer.core import OptExecutor, strict_equal

            rule = next(k for k, v in self.stats.fired.items() if v != before_fired.get(k, 0))
            self.checked += 1
            outcomes = []
            for n in (node, result):
                try:
                    outcomes.append(("ok", OptExecutor(self.catalog).execute(n)))
                except (AssertionError, ZeroDivisionError) as e:
                    outcomes.append(("error", type(e).__name__))
            (k1, v1), (k2, v2) = outcomes
            if k1 == "ok" and (k2 != "ok" or not strict_equal(v1, v2)):
                self.failures.append((rule, f"{v1!r} vs {v2!r}"))
        return result
