import json
import math
import random
import struct

random.seed(7)
t = {"e": "float", "card": [False], "opt": False}
vals = []
while len(vals) < 200000:
    bits = random.getrandbits(64)
    v = struct.unpack("<d", struct.pack("<Q", bits))[0]
    if random.random() < 0.3:
        # exact ties: integers plus a quarter near 2^50
        v = float(random.randint(2**48, 2**52)) + random.choice([0.25, 0.5, 0.75])
    if math.isnan(v) or math.isinf(v):
        continue
    vals.append(v)
for i in range(0, len(vals), 100):
    chunk = vals[i : i + 100]
    print(json.dumps({"type": t, "value": [{"f": repr(v)} for v in chunk], "expected": json.dumps(chunk, indent=2, sort_keys=True)}))
