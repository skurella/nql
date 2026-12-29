"""cmp.py queries.jsonl py.out rs.out [-v]: report each query where the two differ."""
import sys, json
qs = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
py = [json.loads(l) for l in open(sys.argv[2])]
rs = [json.loads(l) for l in open(sys.argv[3])]
assert len(qs) == len(py) == len(rs), (len(qs), len(py), len(rs))
n = 0; kinds = {}; parse_disagree = 0
for q, a, b in zip(qs, py, rs):
    pa = 'err' in a and a['err'][0] == 'parse'; pb = 'err' in b and b['err'][0] == 'parse'
    if pa or pb:
        if pa != pb: parse_disagree += 1
        continue  # the parser is R1's (decision 3: keywords)
    b = json.loads(json.dumps(b))
    if a != b:
        n += 1
        keys = [k for k in set(a) | set(b) if a.get(k) != b.get(k)]
        kinds[tuple(sorted(keys))] = kinds.get(tuple(sorted(keys)), 0) + 1
        if n <= (int(sys.argv[4]) if len(sys.argv) > 4 else 15):
            print('QUERY', q)
            for k in sorted(keys):
                print('  py', k, json.dumps(a.get(k), ensure_ascii=False)); print('  rs', k, json.dumps(b.get(k), ensure_ascii=False))
ok = sum(1 for a in py if 'plan' in a)
print(f'{len(qs)} queries, {ok} build in python, {sum(1 for a in py if "panic" in a)} py exceptions, {sum(1 for a in rs if "panic" in a)} rust panics, {n} differ', kinds, f'; {parse_disagree} parse/non-parse disagreements skipped')
