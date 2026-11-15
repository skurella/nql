"""Approach D: a Cascades/Volcano-style memo, on the e-graph's data
structure (groups = e-classes, group expressions = e-nodes, the same type
analysis and alignment unification).

What differs from equality saturation:

- Exploration is top-down and on demand. `optimize_group(root)` optimizes
  each expression of the group: it explores a child group only when a
  rule's pattern looks into that child, then optimizes the inputs. Groups
  reachable only through alternatives that are never explored stay
  unexplored.
- Each rule is applied at most once per group expression (Cascades'
  per-expression rule bitmask), so termination needs no saturation check,
  but a rule that only matches after a child group gains an expression
  later is missed unless that child is explored before the rule runs.
- No congruence closure: when a rule shows two groups equal they are
  merged, but parents are not re-hashed, so congruent duplicates can
  remain.

Costing is bottom-up with the same cost functions as the e-graph, and the
winner per group is extracted the same way.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Any

from nql.optimizer.core import Node
from nql.optimizer.egraph import ClassId, CostFn, EGraph, EGraphAccess, ENode, extract, tree_size
from nql.optimizer.pattern import Match, Pat, Rule, _kind_matches, _match_node, instantiate


@dataclass
class CascadesStats:
    rule_applications: int = 0
    matches: int = 0
    merges: int = 0
    explored_groups: int = 0
    fired: dict[str, int] = field(default_factory=dict)


class BudgetExceeded(Exception):
    pass


class Cascades:
    def __init__(self, g: EGraph, rules: Sequence[Rule], max_enodes: int = 20_000) -> None:
        self.max_enodes = max_enodes
        self.max_applications = 2 * max_enodes
        self.max_bindings = 10 * max_enodes
        self.bindings = 0
        self.g = g
        self.rules = list(rules)
        self.access = EGraphAccess(g)
        self.applied: set[tuple[ENode, str]] = set()
        self.explored: set[ClassId] = set()
        self.exploring: set[ClassId] = set()
        self.stats = CascadesStats()

    def _needs_child(self, pat: Any, i: int) -> bool:
        """Whether `pat` looks into its i-th child (needs it explored)."""
        if not isinstance(pat, Pat):
            return False
        if pat.kind == "Projection":
            return isinstance(pat.input, Pat) and i == -1
        return i < len(pat.args) and isinstance(pat.args[i], Pat)

    def explore_group(self, c: ClassId) -> None:
        c = self.g.find(c)
        if c in self.explored or c in self.exploring:
            return
        self.exploring.add(c)
        self.stats.explored_groups += 1
        done: set[ENode] = set()
        while True:
            c = self.g.find(c)
            pending = [n for n in self.g.classes[c].nodes if n not in done]
            if not pending:
                break
            for n in pending:
                done.add(n)
                self.apply_rules(c, n)
        self.exploring.discard(c)
        self.explored.add(self.g.find(c))

    def apply_rules(self, c: ClassId, n: ENode) -> None:
        kind_name, ps, kids = n
        for rule in self.rules:
            if (n, rule.name) in self.applied:
                continue
            if not _kind_matches(rule.lhs.kind, kind_name):
                continue
            self.applied.add((n, rule.name))
            self.stats.rule_applications += 1
            # Exploration need not terminate: without congruence closure a
            # rule can keep re-firing on congruent duplicates it created
            # (`restrict_projection` on `{a: results.{*}, b: results[true]}`).
            if self.stats.rule_applications > self.max_applications or (
                self.stats.rule_applications % 200 == 0 and self.g.node_count() > self.max_enodes
            ):
                raise BudgetExceeded
            # Explore the children the pattern looks into first.
            if rule.lhs.kind == "Projection":
                if self._needs_child(rule.lhs, -1) and ps[1]:
                    self.explore_group(kids[-1])
            else:
                for i, kid in enumerate(kids):
                    if self._needs_child(rule.lhs, i):
                        self.explore_group(kid)
            from nql.optimizer.egraph import _param_dict

            params = _param_dict(kind_name, ps)
            envs = list(_match_node(rule.lhs, kind_name, params, kids, self.access, {"self": c}))
            self.bindings += len(envs)
            if self.bindings > self.max_bindings:
                raise BudgetExceeded
            for env in envs:
                m = Match(env, self.g)
                if rule.guard is not None and not rule.guard(m):
                    continue
                rhs = rule.rhs
                result = (
                    rhs(m) if callable(rhs) and not hasattr(rhs, "kind") else instantiate(rhs, m)
                )
                if result is None:
                    continue
                self.stats.matches += 1
                if self.g.find(result) != self.g.find(c):
                    self.stats.fired[rule.name] = self.stats.fired.get(rule.name, 0) + 1
                    self.stats.merges += 1
                    self.g.union(c, result)
                    c = self.g.find(c)

    def optimize_group(self, c: ClassId, seen: set[ClassId] | None = None) -> None:
        """Explore the group, then optimize the inputs of every expression."""
        seen = set() if seen is None else seen
        c = self.g.find(c)
        if c in seen:
            return
        seen.add(c)
        self.explore_group(c)
        for n in list(self.g.classes[self.g.find(c)].nodes):
            for kid in n[2]:
                self.optimize_group(kid, seen)


def optimize_cascades(
    root: Node, rules: Sequence[Rule] | None = None, cost_fn: CostFn = tree_size
) -> tuple[Node, dict[str, Any]]:
    from nql.optimizer.rules_dsl import RULES

    g = EGraph()
    c = g.add_plan(root)
    engine = Cascades(g, RULES if rules is None else rules)
    stop = "explored"
    try:
        engine.optimize_group(c)
    except (BudgetExceeded, RecursionError):
        stop = "budget"
    # Merges were not followed by congruence closure; extraction only needs
    # each class's e-nodes canonical.
    for cls in g.classes.values():
        cls.nodes = list(dict.fromkeys(g.canonicalize(n) for n in cls.nodes))
    out = extract(g, c, cost_fn)
    st = engine.stats
    return out, {
        "rule_applications": st.rule_applications,
        "matches": st.matches,
        "merges": st.merges,
        "explored": st.explored_groups,
        "stop": stop,
        "enodes": g.node_count(),
        "fired": st.fired,
    }
