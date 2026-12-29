"""For keyword-before-':' rows where Rust fails later: is Rust's error Python's on the renamed query?"""
import json, sys, random
sys.path.insert(0, "/tmp/claude-0/s/013218108222/scratchpad/rv")
import probe
from tools import parse_diff, rust_diff, querydiff
from tools.parse_probe import outcome as python_parse
import dataclasses

def renamed_any(query, py):
    """with_names_for_keywords without its final 'must parse' condition."""
    renamed = {}
    while (m := parse_diff.keyword_before_colon(query, py)) is not None:
        keyword = m.group().split()[0].split("--")[0]
        name = parse_diff.unused_name(query, len(keyword))
        if name is None: return None
        renamed[name] = keyword
        query = query[:m.start()] + name + query[m.start() + len(keyword):]
        py = python_parse(querydiff.parser(), query)
    return query, renamed, py

qs = [q for q in parse_diff.generate(60000, 11)]
py = parse_diff.probe([sys.executable, "-m", "tools.parse_probe"], parse_diff.PYTHON_DIR, qs)
rs = parse_diff.probe([str(parse_diff.RUST_BIN), "parse-probe"], parse_diff.ROOT, qs)
n = same = 0; bad = []
for q, p, r in zip(qs, py, rs):
    if p == r or r["section"] != "parse error": continue
    if parse_diff.classify(q, p, r) != "keyword before ':' (decision 3)": continue
    got = renamed_any(q, p)
    if got is None: continue
    q2, names, p2 = got
    text = json.dumps(p2)
    for name, kw in names.items(): text = text.replace(name, kw)
    n += 1
    if json.loads(text) == r: same += 1
    else: bad.append((q, q2, p2, r))
print("rust fails later:", n, "equal to python on the renamed query:", same)
for q, q2, p2, r in bad[:6]:
    print(repr(q), "|", repr(q2)); print("   py renamed:", p2["section"], p2["text"].split("\n")[0]); print("   rs:", r["text"].split("\n")[0])
