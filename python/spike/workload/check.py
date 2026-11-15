import time
from nql.optimizer.core import node_count
from spike import harness as H
from spike.workload.tpch_queries import NESTED, TPCH

H.use_tpch()
for name, q, _ in TPCH + NESTED:
    try:
        t = time.perf_counter()
        root = H.plan(q)
        t1 = time.perf_counter()
        outs = [H.execute(root, c) for c in H.CATALOGS]
        t2 = time.perf_counter()
        print(
            f"{name:<45} lines {q.count(chr(10)):3d} nodes {node_count(root):4d} plan {1000 * (t1 - t):5.0f}ms exec {1000 * (t2 - t1):6.0f}ms",
            [o[0] if o[0] == "ok" else o[1][:40] for o in outs],
        )
    except Exception as e:
        print(f"{name:<45} FAILED {type(e).__name__}: {str(e)[:150]}")
