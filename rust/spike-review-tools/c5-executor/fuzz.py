import json
import math
import random
import sys

random.seed(int(sys.argv[1]) if len(sys.argv) > 1 else 1)

ALPHABET = (
    list("abcXYZ019 _-/") + ['"', "\\", "\n", "\r", "\t", "\b", "\f", "\x00", "\x01", "\x1f", "\x7f", "\x80", "é", "ß", "☃", " ", " ", "😀", "\U0001f9ff", "\U0010ffff", "￿", "퟿", ""]
)
FLOATS = [0.0, -0.0, 1.0, -1.5, 0.1, 1e16, 1e15, 1.5e-7, 1e-4, 123456789.125, 5e-324, 1.7976931348623157e308, 2.5e22, 9007199254740993.0, float("inf"), float("-inf"), float("nan"), 0.30000000000000004, 1e100, 12345678901234567.0]
NAMES = ["a", "b", "B", "é", "a_", "z", "A", "ab", "\U0001f600", "￿", "x y", 'q"', "k\n"]


def rtext():
    return "".join(random.choice(ALPHABET) for _ in range(random.randint(0, 6)))


def rtype(depth=0):
    r = random.random()
    if depth < 2 and r < 0.3:
        names = random.sample(NAMES, random.randint(0, 4))
        e = [[n, rtype(depth + 1)] for n in names]
    else:
        e = random.choice(["int", "float", "text", "bool"])
    card = [random.random() < 0.3 for _ in range(random.choice([0, 0, 1, 1, 2, 3]))] if depth == 0 else [random.random() < 0.3 for _ in range(random.choice([0, 0, 1, 2]))]
    return {"e": e, "card": card, "opt": random.random() < 0.3}


def rvalue(t, level=0):
    if level < len(t["card"]):
        if t["card"][level] and random.random() < 0.2:
            return None, None
        n = random.choice([0, 1, 2, 3])
        items = [rvalue(t, level + 1) for _ in range(n)]
        return [i[0] for i in items], [i[1] for i in items]
    if t["opt"] and random.random() < 0.2:
        return None, None
    e = t["e"]
    if isinstance(e, list):
        enc, py = {}, {}
        for name, ft in e:
            a, b = rvalue(ft)
            enc[name], py[name] = a, b
        return enc, py
    if e == "int":
        v = random.choice([0, 1, -1, 2**53 + 1, -(2**63), 2**63 - 1, random.randint(-1000, 1000)])
        return v, v
    if e == "float":
        v = random.choice(FLOATS + [random.uniform(-1e6, 1e6), random.random() * 10 ** random.randint(-20, 20)])
        r = "nan" if math.isnan(v) else ("inf" if v == math.inf else ("-inf" if v == -math.inf else repr(v)))
        return {"f": r}, v
    if e == "bool":
        v = random.random() < 0.5
        return v, v
    v = rtext()
    return v, v


for _ in range(int(sys.argv[2]) if len(sys.argv) > 2 else 2000):
    t = rtype()
    enc, py = rvalue(t)
    expected = json.dumps(py, indent=2, sort_keys=True)
    print(json.dumps({"type": t, "value": enc, "expected": expected}))
