"""A join of two logs with few keys and a time bound: by a link, and by an equality."""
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
Q = {"link": 'orders.{id, t: ts, x: count(pays[ts < add_seconds(t, -60) and ts > add_seconds(t, -120)])}',
     "equality": 'orders.(o => {id: o.id, x: count(pays[k = o.k and ts < add_seconds(o.ts, -60) and ts > add_seconds(o.ts, -120)])})'}
lim = lambda: resource.setrlimit(resource.RLIMIT_AS, (6 << 30, 6 << 30))
for name, q in Q.items():
    for how in (["-t", "ndjson"], ["--follow", "--final", "-t", "ndjson"]):
        t = time.time(); p = subprocess.Popen([NQ, *how, q], stdout=open("out", "w"), stderr=open("err", "w"), preexec_fn=lim)
        if "--follow" in how:
            size = -1
            while p.poll() is None and time.time() - t < 25:
                time.sleep(1); now = os.path.getsize("out")
                if now == size and now: break
                size = now
            took = time.time() - t; mem = open(f"/proc/{p.pid}/status").read().split("VmHWM:")[1].split()[0] if p.poll() is None else "0"; p.send_signal(2); p.wait()
        else:
            _, c, r = os.wait4(p.pid, 0); mem = r.ru_maxrss; took = time.time() - t
        print(f"{name:9} {' '.join(how):28} {took:5.1f} s {int(mem)//1024:6} MB  {sum(1 for _ in open('out'))} rows", (open("err").read().strip().splitlines() or [''])[-1][:80])
