"""The rule set of `rules_py`, in the pattern language (approach B).

Every rule here is engine-neutral: it runs on the hash-consed DAG through
the strategy engine and is e-matched by the e-graph.
"""

from __future__ import annotations

from typing import Any

from nql.exec.ops import BINARY_OPS, UNARY_OPS
from nql.optimizer.pattern import ANY, Match, P, Rule, T, V
from nql.optimizer.rules_py import TOTAL_AGGREGATES, total_binary

a, b, d, d2, p, x, y, pred, key, fs, f, z, z2, o, va, vb = (
    V(n) for n in "a b d d2 p x y pred key fs f z z2 o va vb".split()
)


def _fold_binary(m: Match) -> Any:
    try:
        value = BINARY_OPS[m.o].apply(m.va, m.vb)
    except ArithmeticError:
        return None
    return m.mk.literal(value)


def _fold_unary(m: Match) -> Any:
    try:
        return m.mk.literal(UNARY_OPS[m.o].apply(m.va))
    except ArithmeticError:
        return None


def _field_of_projection(m: Match) -> Any:
    return dict(m.fs)[m.f]


def _restricted_fields(m: Match) -> Any:
    mk = m.mk
    fields = tuple((name, mk.outer_filter(child, m.pred)) for name, child in m.fs)
    return mk.projection(fields, mk.outer_filter(m.x, m.pred))


def _identity_projection(m: Match) -> Any:
    fields = m.fs
    if not fields:
        return None
    # Read the access nodes back through the constructors: the interner and
    # the e-graph both answer `as_field_access` and `same`.
    mk = m.mk
    producer = None
    for name, child in fields:
        info = mk.as_field_access(child)
        if info is None or info[1] != name:
            return None
        if producer is not None and not mk.same(producer, info[0]):
            return None
        producer = info[0]
    assert producer is not None
    if mk.type_of(producer) != mk.type_of(m.self):
        return None
    return producer


RULES: list[Rule] = [
    # --- shortcut
    Rule(
        "field_of_projection",
        P.FieldAccess(P.Projection(fields=fs), field=f),
        _field_of_projection,
        doc="FieldAccess(Projection{.., f: x, ..}, f) -> x",
    ),
    # --- fold
    Rule(
        "fold_binary",
        P.BinaryExpr(P.Literal(value=va), P.Literal(value=vb), op=o),
        _fold_binary,
    ),
    Rule(
        "fold_unary",
        P.UnaryExpr(P.Literal(value=va), op=o),
        _fold_unary,
    ),
    # --- lift
    Rule(
        "field_into_lift",
        P.FieldAccess(P.Lift(p, d, zip=z), field=f),
        T.Lift(T.FieldAccess(p, field=f), d, zip=z),
    ),
    Rule(
        "binary_out_of_lift",
        P.BinaryExpr(P.Lift(a, d, zip=z), P.Lift(b, d2, zip=z), op=o),
        T.Lift(T.BinaryExpr(a, b, op=o), d, zip=z),
        guard=lambda m: (
            m.card("a") == m.card("b")
            and m.card("d") == m.card("d2")
            and total_binary(m.o, m.mk.type_of(m.a).element, m.mk.type_of(m.b).element)
        ),
    ),
    Rule(
        "unary_out_of_lift",
        P.UnaryExpr(P.Lift(a, d, zip=z), op=o),
        T.Lift(T.UnaryExpr(a, op=o), d, zip=z),
    ),
    Rule(
        "aggregate_out_of_lift",
        P.Aggregate(P.Lift(p, d, zip=z), op=o, depth=V("k")),
        lambda m: m.mk.lift(m.mk.aggregate(m.o, m.p, m.z + m.k - m.depth("d")), m.d, m.z),
        guard=lambda m: m.k >= m.depth("d") and m.o in TOTAL_AGGREGATES,
    ),
    Rule(
        "lift_reassociate",
        P.Lift(x, P.Lift(V("q"), d, zip=0), zip=0),
        T.Lift(T.Lift(x, V("q"), zip=0), d, zip=0),
        guard=lambda m: m.depth("q") > 0,
    ),
    Rule(
        "lift_common_broadcast",
        P.Lift(P.Lift(a, d, zip=0), P.Lift(V("q"), d2, zip=0), zip=z),
        lambda m: m.mk.lift(m.mk.lift(m.a, m.q, m.z - m.depth("d")), m.d, 0),
        guard=lambda m: (
            m.card("d") == m.card("d2")
            and m.z >= m.depth("d")
            and m.z - m.depth("d") < m.depth("q")
        ),
    ),
    Rule(
        "lift_of_lift",
        P.Lift(P.Lift(p, d, zip=z), d2, zip=z2),
        T.Lift(p, d2, zip=z),
        guard=lambda m: m.z2 == m.depth("d"),
    ),
    # A lift reads only its donor's shape; a table projection only its
    # input's. Each shape source is its own rule.
    Rule(
        "donor_projection",
        P.Lift(p, P.Projection(fields=ANY, input=d), zip=z),
        T.Lift(p, d, zip=z),
    ),
    Rule(
        "donor_field",
        P.Lift(p, P.FieldAccess(d, field=ANY, as_="donor"), zip=z),
        T.Lift(p, d, zip=z),
        guard=lambda m: m.depth("d") == m.depth("donor"),
    ),
    Rule(
        "donor_lift",
        P.Lift(p, P.Lift(a, d, zip=z2), zip=z),
        T.Lift(p, d, zip=z),
        guard=lambda m: m.depth("a") == m.z2,
    ),
    Rule(
        "donor_binary",
        P.Lift(p, P.BinaryExpr(d, ANY, op=ANY), zip=z),
        T.Lift(p, d, zip=z),
    ),
    Rule(
        "donor_unary",
        P.Lift(p, P.UnaryExpr(d, op=ANY), zip=z),
        T.Lift(p, d, zip=z),
    ),
    Rule(
        "input_projection",
        P.Projection(fields=fs, input=P.Projection(fields=ANY, input=d)),
        lambda m: m.mk.projection(m.fs, m.d),
    ),
    Rule(
        "input_field",
        P.Projection(fields=fs, input=P.FieldAccess(d, field=ANY)),
        lambda m: m.mk.projection(m.fs, m.d),
        guard=lambda m: m.depth("d") == m.depth("self"),
    ),
    Rule(
        "input_lift",
        P.Projection(fields=fs, input=P.Lift(a, d, zip=z)),
        lambda m: m.mk.projection(m.fs, m.d),
        guard=lambda m: m.depth("a") == m.z,
    ),
    Rule(
        "input_binary",
        P.Projection(fields=fs, input=P.BinaryExpr(d, ANY, op=ANY)),
        lambda m: m.mk.projection(m.fs, m.d),
    ),
    Rule(
        "input_unary",
        P.Projection(fields=fs, input=P.UnaryExpr(d, op=ANY)),
        lambda m: m.mk.projection(m.fs, m.d),
    ),
    Rule(
        "identity_projection",
        P.Projection(fields=fs, input=ANY),
        _identity_projection,
    ),
    # --- restrict: a filter of axis k-1 (k = the predicate's depth) moves
    # into whatever computes that axis pointwise.
    Rule(
        "restrict_binary",
        P.Filtering(P.BinaryExpr(a, b, op=o), pred),
        T.BinaryExpr(T.Filtering(a, pred), T.Filtering(b, pred), op=o),
    ),
    Rule(
        "restrict_unary",
        P.Filtering(P.UnaryExpr(a, op=o), pred),
        T.UnaryExpr(T.Filtering(a, pred), op=o),
    ),
    Rule(
        "restrict_field",
        P.Filtering(P.FieldAccess(x, field=f), pred),
        T.FieldAccess(T.Filtering(x, pred), field=f),
        guard=lambda m: m.depth("x") >= m.depth("pred"),
    ),
    Rule(
        "restrict_lift_zipped",
        P.Filtering(P.Lift(p, d, zip=z), pred),
        T.Lift(T.Filtering(p, pred), T.Filtering(d, pred), zip=z),
        guard=lambda m: m.depth("pred") <= m.z,
    ),
    Rule(
        "restrict_lift_broadcast",
        P.Filtering(P.Lift(p, d, zip=z), pred),
        T.Lift(p, T.Filtering(d, pred), zip=z),
        guard=lambda m: m.z < m.depth("pred") <= m.depth("d"),
    ),
    Rule(
        "restrict_projection",
        P.Filtering(P.Projection(fields=fs, input=x), pred),
        _restricted_fields,
    ),
    Rule(
        "restrict_aggregate",
        P.Filtering(P.Aggregate(a, op=o, depth=V("k")), pred),
        T.Aggregate(T.Filtering(a, pred), op=o, depth=V("k")),
        guard=lambda m: m.k >= m.depth("pred"),
    ),
    Rule(
        "filter_true",
        P.Filtering(x, P.Literal(value=True)),
        x,
        tags=frozenset({"removes-alignment"}),
    ),
    Rule(
        "filter_true_lifted",
        P.Filtering(x, P.Lift(P.Literal(value=True), ANY, zip=ANY)),
        x,
        tags=frozenset({"removes-alignment"}),
    ),
]

# Restriction through a filter or group of a deeper axis: not in RULES, see
# rules_py.restrict_inner.
RESTRICT_INNER: list[Rule] = [
    Rule(
        "restrict_filter",
        P.Filtering(P.Filter(y, p), pred),
        T.Filter(T.Filtering(y, pred), T.Filtering(p, pred)),
        guard=lambda m: m.depth("y") > m.depth("pred"),
    ),
    Rule(
        "restrict_group",
        P.Filtering(P.GroupBy(y, key), pred),
        T.GroupBy(T.Filtering(y, pred), T.Filtering(key, pred)),
        guard=lambda m: m.depth("y") > m.depth("pred"),
    ),
]
