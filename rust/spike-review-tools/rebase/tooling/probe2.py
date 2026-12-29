import json, sys
sys.path.insert(0, "/tmp/claude-0/s/013218108222/scratchpad/rv")
import probe
qs = json.load(open("/tmp/claude-0/s/013218108222/scratchpad/rv/" + sys.argv[1]))
cat = sys.argv[2]
b = probe.run([(cat, q) for q in qs], show=False)
from tools import querydiff
for key, items in b.items():
    for it in items:
        if key == "identical" and "-v" not in sys.argv:
            continue
        print(f"[{key}] flags={it['flags']} {it['query']!r}")
        print("    py:", querydiff.short(it['python'])); print("    rs:", querydiff.short(it['rust']))
print({k: len(v) for k, v in b.items()})
