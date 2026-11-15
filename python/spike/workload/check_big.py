import sys, threading, time
from nql.optimizer.core import node_count
from spike import harness as H
from spike.workload.big import big_query, dashboard

H.use_tpch()
threading.stack_size(512 * 1024 * 1024)


def main():
    qs = [("dashboard", dashboard())] + [
        (f"big n={n} seed={s}", big_query(n, s)) for n in (10, 50, 200, 800) for s in range(3)
    ]
    for name, q in qs:
        try:
            t = time.perf_counter()
            root = H.plan(q)
            t1 = time.perf_counter()
            out = H.execute(root)
            t2 = time.perf_counter()
            print(
                f"{name:<22} lines {q.count(chr(10)):5d} nodes {node_count(root):6d} plan {1000 * (t1 - t):6.0f}ms exec {1000 * (t2 - t1):7.0f}ms {out[0]} {'' if out[0] == 'ok' else out[1][:60]}",
                flush=True,
            )
        except Exception as e:
            print(f"{name:<22} FAILED {type(e).__name__}: {str(e)[:200]}", flush=True)


th = threading.Thread(target=main)
th.start()
th.join()
