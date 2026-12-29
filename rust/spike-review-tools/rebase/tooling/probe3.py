import json, sys
sys.path.insert(0, "/tmp/claude-0/s/013218108222/scratchpad/rv")
sys.argv.append("--emulate")
import full, probe   # full installs the emulating _flagging
MAX = "9223372036854775807"; MIN = f"(-{MAX} - 1)"
qs = [l.rstrip("\n").replace("MAX", MAX).replace("MIN", MIN) for l in open("/tmp/claude-0/s/013218108222/scratchpad/rv/q1.txt") if l.strip()]
qs += json.load(open("/tmp/claude-0/s/013218108222/scratchpad/rv/q3.json"))
b = probe.run([("casts", q) for q in dict.fromkeys(qs)], show=False)
from tools import querydiff
for key, items in b.items():
    print(len(items), key, "| flagged:", sum(1 for i in items if "arithmetic" in i["flags"]))
    if key != "identical" and "literal" not in key:
        for it in items:
            print("   ", it["query"], "| py:", it["python"][-1][:60], "| rs:", it["rust"][-1][:60])
