"""A join of two logs with few keys and a time bound, written in several ways.

join_memory.py NQ ROWS: runs each once and followed, and prints a fault for a
run that takes too long or too much memory.
"""
import os, random, resource, subprocess, sys, tempfile, time
NQ = os.path.abspath(sys.argv[1]); N = int(sys.argv[2])
os.chdir(tempfile.mkdtemp())
from datetime import datetime, timedelta
random.seed(3); t0 = datetime(2026, 3, 1)
with open("orders.ndjson", "w") as o, open("pays.ndjson", "w") as p:
    for i in range(N):
        t = (t0 + timedelta(seconds=i)).strftime("%Y-%m-%dT%H:%M:%SZ")
        o.write('{"id":%d,"k":%d,"ts":"%s"}\n' % (i, random.randrange(3), t)); p.write('{"id":%d,"k":%d,"ts":"%s"}\n' % (i, random.randrange(3), t))
open("nq.yaml", "w").write('''sources:
  orders: {path: orders.ndjson, type: "struct(id: int, k: int, ts: timestamp)", event_time: ts, lateness: 0s}
  pays: {path: pays.ndjson, type: "struct(id: int, k: int, ts: timestamp)", event_time: ts, lateness: 0s}
links:
  orders.pays: {to: pays, on: {k: k}}
''')
AGO = "ts < add_seconds({0}, -60) and ts > add_seconds({0}, -120)"
Q = {"link": "orders.{id, t: ts, x: count(pays[%s])}" % AGO.format("t"),
     "equality": "orders.(o => {id: o.id, x: count(pays[k = o.k and %s])})" % AGO.format("o.ts"),
     "renamed": "orders.{o: k, t: ts, x: count(pays[k = o and %s])}" % AGO.format("t"),
     "window": 'orders.(o => {id: o.id, x: count(pays[k = o.k and ts >= o.ts and ts < add(o.ts, "2 minutes")])})'}
# What a run of N=20000 may take; a line over it is a fault.
SECONDS, MB = 10, 300
faults = 0
lim = lambda: resource.setrlimit(resource.RLIMIT_AS, (6 << 30, 6 << 30))
for name, q in Q.items():
    for how in (["-t", "ndjson"], ["--follow", "--final", "-t", "ndjson"]):
        t = time.time(); p = subprocess.Popen([NQ, *how, q], stdout=open("out", "w"), stderr=open("err", "w"), preexec_fn=lim)
        if "--follow" in how:
            # Until the rows are all out, or no more have come for five seconds.
            size, since, came = -1, t, t
            while p.poll() is None and time.time() - t < 60:
                time.sleep(0.2)
                now = os.path.getsize("out")
                if now != size:
                    size, came = now, time.time()
                with open("out", "rb") as out:
                    done = sum(1 for _ in out) >= N - 200
                if done or (now and time.time() - came > 5):
                    break
            took = (came if not done else time.time()) - t; mem = open(f"/proc/{p.pid}/status").read().split("VmHWM:")[1].split()[0] if p.poll() is None else "0"; p.send_signal(2); p.wait()
        else:
            _, c, r = os.wait4(p.pid, 0); mem = r.ru_maxrss; took = time.time() - t
        rows, mb = sum(1 for _ in open("out")), int(mem) // 1024
        said = (open("err").read().strip().splitlines() or [""])[-1][:80]
        print(f"{name:9} {' '.join(how):28} {took:5.1f} s {mb:6} MB  {rows} rows", said)
        # A followed query holds back the rows that are not yet final.
        short = rows < N if "--follow" not in how else rows < N - 200
        for fault, what in ((took >= SECONDS, "too slow"), (mb >= MB, "too much memory"), (short, "rows missing")):
            if fault:
                faults += 1
                print(f"FAULT: {name} {' '.join(how)}: {what}")
sys.exit(1 if faults else 0)
