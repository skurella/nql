"""Approach B: a declarative pattern language for LQP rewrites.

A rule is `Rule(name, lhs, rhs, guard)`:

- `lhs` is a pattern: `P.Kind(child patterns..., param=value-or-var)`, a
  variable `V("x")` (matches anything, binds it), or `ANY`.
  `P.Projection(fields=V("fs"), input=...)` binds the tuple of
  `(name, child)` pairs. `P.Filtering(x, p)` matches a `FilterNode` or an
  `OuterFilterNode` (a filter of any axis). A variable used twice must bind
  the same node (with hash-consing: structurally equal).
- `guard(m)` is a predicate over the match `m`; `m.card("x")` gives the
  cardinality of a binding, so guards state shape conditions declaratively.
- `rhs` is a template, `T.Kind(...)` with variables, or a function
  `rhs(m) -> node` for replacements a template cannot say.

Rules do not know which engine runs them: matching goes through an `Access`
(how to read a term's kind, params and children) and building through a
constructor API (`Interner`, or the e-graph's). The same rules run on the
hash-consed DAG (`DagAccess`) and are e-matched in the e-graph.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
from typing import Any, Protocol

from nql.optimizer.core import Interner, Node, OuterFilterNode, children, kind
from nql.planner import lqp

# --- Patterns -----------------------------------------------------------------


@dataclass(frozen=True)
class V:
    name: str


class _Any:
    def __repr__(self) -> str:
        return "_"


ANY = _Any()

# Param names per kind, and how to read them off a node.
PARAMS: dict[str, Callable[[Node], dict[str, Any]]] = {
    "Literal": lambda n: {"value": n.value},
    "Scan": lambda n: {"key": n.key},
    "FieldAccess": lambda n: {"field": n.field_name},
    "Lift": lambda n: {"zip": n.zip_depth},
    "BinaryExpr": lambda n: {"op": n.op.symbol},
    "UnaryExpr": lambda n: {"op": n.op.symbol},
    "Aggregate": lambda n: {"op": n.op.name, "depth": len(n.output_type.cardinality)},
    "Projection": lambda n: {},
    "Filter": lambda n: {},
    "OuterFilter": lambda n: {},
    "GroupBy": lambda n: {},
}


@dataclass(frozen=True)
class Pat:
    kind: str
    args: tuple[Any, ...] = ()
    params: tuple[tuple[str, Any], ...] = ()
    fields: Any = None  # Projection only: V or ANY
    input: Any = None  # Projection only: pattern, None (no input) or ANY
    bind: str | None = None  # also bind the matched term to this name

    def __repr__(self) -> str:
        inner = [repr(a) for a in self.args]
        if self.kind == "Projection":
            inner = [f"fields={self.fields!r}", f"input={self.input!r}"]
        inner += [f"{k}={v!r}" for k, v in self.params]
        return f"{self.kind}({', '.join(inner)})"


class _PatBuilder:
    def __getattr__(self, kind_name: str) -> Callable[..., Pat]:
        def make(
            *args: Any,
            fields: Any = None,
            input: Any = ANY,  # noqa: A002
            as_: str | None = None,
            **params: Any,
        ) -> Pat:
            return Pat(kind_name, tuple(args), tuple(sorted(params.items())), fields, input, as_)

        return make


P = _PatBuilder()
T = P  # templates use the same syntax


# --- Matching -----------------------------------------------------------------


class Access(Protocol):
    """How the matcher reads terms: a DAG node or an e-class."""

    def alternatives(self, term: Any) -> Iterator[tuple[str, dict[str, Any], tuple[Any, ...], Any]]:
        """(kind, params, children, raw) for each way to see `term` as a
        node: one way for a DAG node, one per e-node for an e-class."""
        ...

    def same(self, a: Any, b: Any) -> bool: ...


class DagAccess:
    def alternatives(self, term: Any) -> Iterator[tuple[str, dict[str, Any], tuple[Any, ...], Any]]:
        k = kind(term)
        yield k, PARAMS[k](term), children(term), term

    def same(self, a: Any, b: Any) -> bool:
        return a is b


def _kind_matches(pattern_kind: str, term_kind: str) -> bool:
    if pattern_kind == "Filtering":
        return term_kind in ("Filter", "OuterFilter")
    return pattern_kind == term_kind


def match(pat: Any, term: Any, access: Access, env: dict[str, Any]) -> Iterator[dict[str, Any]]:
    """Every extension of `env` under which `pat` matches `term`."""
    if pat is ANY:
        yield env
        return
    if isinstance(pat, V):
        if pat.name in env:
            if access.same(env[pat.name], term):
                yield env
            return
        yield {**env, pat.name: term}
        return
    assert isinstance(pat, Pat)
    for term_kind, term_params, kids, _raw in access.alternatives(term):
        if not _kind_matches(pat.kind, term_kind):
            continue
        env0 = env if pat.bind is None else {**env, pat.bind: term}
        yield from _match_node(pat, term_kind, term_params, kids, access, env0)


def _same_param(want: Any, have: Any) -> bool:
    # 1, 1.0 and True are different literals.
    return type(want) is type(have) and want == have


def _match_node(
    pat: Pat,
    term_kind: str,
    term_params: dict[str, Any],
    kids: tuple[Any, ...],
    access: Access,
    env: dict[str, Any],
) -> Iterator[dict[str, Any]]:
    env1: dict[str, Any] = dict(env)
    for name, want in pat.params:
        have = term_params[name]
        if want is ANY:
            continue
        if isinstance(want, V):
            if want.name in env1 and not _same_param(env1[want.name], have):
                return
            env1[want.name] = have
        elif not _same_param(want, have):
            return
    if pat.kind == "Projection":
        # Children are the fields, then the input if there is one.
        has_input = len(kids) == len(term_params.get("_names", ())) + 1
        names = term_params.get("_names", ())
        field_kids = kids[: len(names)]
        input_kid = kids[len(names)] if has_input else None
        if isinstance(pat.fields, V):
            env1[pat.fields.name] = tuple(zip(names, field_kids, strict=True))
        if pat.input is None:
            if input_kid is not None:
                return
            yield env1
            return
        if input_kid is None:
            if pat.input is ANY:
                yield env1
            return
        yield from match(pat.input, input_kid, access, env1)
        return
    if len(pat.args) != len(kids):
        return
    yield from _match_args(pat.args, kids, access, env1)


def _match_args(
    pats: tuple[Any, ...], kids: tuple[Any, ...], access: Access, env: dict[str, Any]
) -> Iterator[dict[str, Any]]:
    if not pats:
        yield env
        return
    for env1 in match(pats[0], kids[0], access, env):
        yield from _match_args(pats[1:], kids[1:], access, env1)


# Projection field names travel as a hidden param so `_match_node` can split
# the children.
PARAMS["Projection"] = lambda n: {"_names": tuple(name for name, _ in n.fields)}


# --- Rules --------------------------------------------------------------------


class Constructors(Protocol):
    """What templates and replacement functions build with: `Interner` for
    the DAG engines, the e-graph for equality saturation."""

    def literal(self, value: Any) -> Any: ...
    def field_access(self, producer: Any, name: str) -> Any: ...
    def lift(self, producer: Any, donor: Any, zip_depth: int) -> Any: ...
    def binary(self, symbol: str, left: Any, right: Any) -> Any: ...
    def unary(self, symbol: str, operand: Any) -> Any: ...
    def aggregate(self, name: str, operand: Any, context_depth: int) -> Any: ...
    def projection(self, fields: tuple[tuple[str, Any], ...], input_node: Any) -> Any: ...
    def filter(self, input_node: Any, predicate: Any) -> Any: ...
    def outer_filter(self, input_node: Any, predicate: Any) -> Any: ...
    def group(self, input_node: Any, key: Any) -> Any: ...
    def type_of(self, term: Any) -> Any: ...
    def literal_value(self, term: Any) -> Any: ...


@dataclass
class Match:
    """A successful match: bindings, plus the constructors to build with."""

    env: dict[str, Any]
    mk: Any

    def __getattr__(self, name: str) -> Any:
        try:
            return self.env[name]
        except KeyError:
            raise AttributeError(name) from None

    def card(self, name: str) -> tuple[Any, ...]:
        return self.mk.type_of(self.env[name]).cardinality

    def depth(self, name: str) -> int:
        return len(self.card(name))


@dataclass
class Rule:
    name: str
    lhs: Pat
    rhs: Any  # Pat template or Callable[[Match], term | None]
    guard: Callable[[Match], bool] | None = None
    doc: str = ""
    tags: frozenset[str] = field(default_factory=frozenset)

    def __repr__(self) -> str:
        return f"{self.name}: {self.lhs!r} => {self.rhs!r}"


def instantiate(template: Any, m: Match) -> Any:
    """Build a template under match `m` with `m.mk`."""
    mk = m.mk
    if isinstance(template, V):
        return m.env[template.name]
    if not isinstance(template, Pat):
        return template
    params = {k: (m.env[v.name] if isinstance(v, V) else v) for k, v in template.params}
    args = [instantiate(a, m) for a in template.args]
    match template.kind:
        case "Literal":
            return mk.literal(params["value"])
        case "FieldAccess":
            return mk.field_access(args[0], params["field"])
        case "Lift":
            return mk.lift(args[0], args[1], params["zip"])
        case "BinaryExpr":
            return mk.binary(params["op"], args[0], args[1])
        case "UnaryExpr":
            return mk.unary(params["op"], args[0])
        case "Aggregate":
            return mk.aggregate(params["op"], args[0], params["depth"])
        case "Filtering":
            return mk.outer_filter(args[0], args[1])
        case "Filter":
            return mk.filter(args[0], args[1])
        case "GroupBy":
            return mk.group(args[0], args[1])
        case kind_name:
            raise AssertionError(f"no template for {kind_name}")


def apply_rule(rule: Rule, term: Any, access: Access, mk: Any) -> Iterator[tuple[Match, Any]]:
    """Each (match, replacement) for `rule` at `term`."""
    for env in match(rule.lhs, term, access, {"self": term}):
        m = Match(env, mk)
        if rule.guard is not None and not rule.guard(m):
            continue
        result = (
            rule.rhs(m)
            if callable(rule.rhs) and not isinstance(rule.rhs, Pat)
            else instantiate(rule.rhs, m)
        )
        if result is None:
            continue
        yield m, result


def explain_failure(pat: Any, term: Any, path: str = "") -> str | None:
    """Where a pattern first fails to match a DAG node, for debugging: None
    if it matches structurally (guards are not checked)."""
    if pat is ANY or isinstance(pat, V):
        return None
    k = kind(term)
    if not _kind_matches(pat.kind, k):
        return f"{path or 'root'}: want {pat.kind}, have {k}"
    have = PARAMS[k](term)
    for name, want in pat.params:
        if not isinstance(want, V) and have[name] != want:
            return f"{path or 'root'}: want {name}={want!r}, have {have[name]!r}"
    if pat.kind == "Projection":
        return None
    for i, (sub, kid) in enumerate(zip(pat.args, children(term), strict=False)):
        failure = explain_failure(sub, kid, f"{path}/{i}")
        if failure is not None:
            return failure
    return None


class DagConstructors(Interner):
    """The interner, with the two read-backs rules use."""

    def type_of(self, term: Node) -> Any:
        return term.output_type

    def literal_value(self, term: Node) -> Any:
        return term.value if isinstance(term, lqp.LiteralNode) else None

    def as_field_access(self, term: Node) -> tuple[Node, str] | None:
        if isinstance(term, lqp.FieldAccessNode):
            return term.producer, term.field_name
        return None

    def same(self, a: Node, b: Node) -> bool:
        return a is b


__all__ = ["ANY", "OuterFilterNode", "P", "Rule", "T", "V"]
