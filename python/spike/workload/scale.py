"""Every engine on the complex workload: TPC-H questions, nested queries, the
dashboard, and generated CTE-chain queries of growing size. Records per
(engine, query): correctness on every catalog, nodes before and after,
optimizer time, rule attempts, e-graph or memo size, rules fired. An engine
that takes longer than `BUDGET` seconds on one query is not run on larger
generated queries.

Writes one JSON object per line to the file given as argv[1].
"""

from __future__ import annotations

import json
import sys
import threading
import time
from collections import Counter
from typing import Any

from nql.optimizer import rules_py as R
from nql.optimizer import strategy as S
from nql.optimizer.cascades import optimize_cascades
from nql.optimizer.core import Interner, node_count, strict_equal, types_alpha_equal
from nql.optimizer.demand import optimize_with_pruning
from nql.optimizer.egraph import depth_weighted, optimize_egraph
from nql.optimizer.passes import optimize_normalizing, optimize_passes, optimize_worklist
from nql.optimizer.rules_dsl import RULES
from spike import harness as H
from spike.workload.big import big_query, dashboard
from spike.workload.tpch_queries import NESTED, TPCH

BUDGET = 120.0
SIZES = [10, 25, 50, 100, 200, 400, 800, 1600, 3200]


def _cse(root: Any) -> tuple[Any, dict[str, Any]]:
    return Interner().import_plan(root), {}


def _innermost(root: Any) -> tuple[Any, dict[str, Any]]:
    out, ctx = S.run(S.innermost(S.Rules(RULES)), root)
    return out, {"attempts": ctx.attempts, "fired": ctx.fired, "memo": len(ctx.memo)}


ENGINES = {
    "CSE": _cse,
    "A1 sweeps": optimize_passes,
    "A2 normalizing": optimize_normalizing,
    "A2 + prune": optimize_with_pruning,
    "A3 worklist": optimize_worklist,
    "B innermost": _innermost,
    "C e-graph": lambda r: optimize_egraph(r, cost_fn=depth_weighted(), max_enodes=200_000),
    "D Cascades": lambda r: optimize_cascades(r, cost_fn=depth_weighted()),
}


def workload() -> list[tuple[str, str, str]]:
    out = [("tpch", name, q) for name, q, _ in TPCH]
    out += [("nested", name, q) for name, q, _ in NESTED]
    out.append(("dashboard", "dashboard", dashboard()))
    for n in SIZES:
        for seed in range(3):
            out.append(("generated", f"cte n={n} seed={seed}", big_query(n, seed)))
    return out


def outcome(root: Any, optimized: Any, befores: list[Any], catalogs: list[Any]) -> str:
    if not types_alpha_equal(root.output_type, optimized.output_type, fixed=H._FIXED):
        return "type-mismatch"
    worst = "same"
    for before, cat in zip(befores, catalogs, strict=True):
        after = H.execute(optimized, cat)
        if before[0] == "ok" and after[0] == "ok":
            if not strict_equal(before[1], after[1]):
                return "value-mismatch"
        elif before[0] == "ok":
            return "error-added"
        elif after[0] == "ok":
            worst = "error-removed"
        elif before[1] != after[1]:
            worst = "error-changed"
    return worst


def main(path: str) -> None:
    H.use_tpch()
    slow: set[str] = set()
    # Resume: keep what an earlier, interrupted run of the same file wrote.
    import os

    done: set[str] = set()
    if os.path.exists(path):
        with open(path) as old:
            done = {json.loads(line)["query"] for line in old if line.strip()}
    with open(path, "a") as f:
        for family, name, q in workload():
            if name in done:
                continue
            root = H.plan(q)
            # Big generated queries: check results on two catalogs to bound time.
            catalogs = (
                H.CATALOGS
                if family != "generated" or name.startswith("cte n=10 ")
                else H.CATALOGS[:2]
            )
            befores = [H.execute(root, c) for c in catalogs]
            for engine, opt in ENGINES.items():
                if engine in slow and family == "generated":
                    continue
                rec: dict[str, Any] = {
                    "family": family,
                    "query": name,
                    "engine": engine,
                    "lines": q.count("\n") + 1,
                    "nodes_before": node_count(root),
                    "work_before": befores[0][2],
                }
                t = time.perf_counter()
                try:
                    optimized, stats = opt(root)
                except Exception as e:  # noqa: BLE001
                    rec.update(outcome="crash", detail=f"{type(e).__name__}: {e}"[:200])
                    f.write(json.dumps(rec) + "\n")
                    f.flush()
                    continue
                rec["seconds"] = time.perf_counter() - t
                if rec["seconds"] > BUDGET:
                    slow.add(engine)
                rec["nodes_after"] = node_count(optimized)
                rec["outcome"] = outcome(root, optimized, befores, catalogs)
                rec["work_after"] = H.execute(optimized, catalogs[0])[2]
                # Summed over every catalog the query ran on: a query can be
                # vacuous on one catalog (Q21 has no qualifying supplier on
                # the first).
                rec["work_before_all"] = sum(b[2] for b in befores)
                rec["work_after_all"] = sum(H.execute(optimized, c)[2] for c in catalogs)
                fired = stats.get("fired", {})
                rec["fired"] = dict(fired)
                for k in (
                    "attempts",
                    "rule_applications",
                    "matches",
                    "enodes",
                    "classes",
                    "iterations",
                    "stop",
                    "memo",
                    "dropped_fields",
                ):
                    if k in stats:
                        rec[k] = stats[k]
                f.write(json.dumps(rec) + "\n")
                f.flush()
                print(
                    f"{name:<36} {engine:<15} {rec['outcome']:<14} "
                    f"{rec['nodes_before']:>6}->{rec['nodes_after']:<6} {rec['seconds']:8.2f}s",
                    flush=True,
                )


if __name__ == "__main__":
    sys.setrecursionlimit(1_000_000)
    threading.stack_size(1024 * 1024 * 1024)
    th = threading.Thread(target=main, args=(sys.argv[1],))
    th.start()
    th.join()
    _ = Counter
