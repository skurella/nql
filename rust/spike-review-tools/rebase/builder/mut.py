"""mut.py SEED N OUT seeds.jsonl...: token mutations of seed queries (same catalog)."""
import sys, json, random, re
seed, n, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
R = random.Random(seed)
seeds = [json.loads(l) for f in sys.argv[4:] for l in open(f) if l.strip()]
seeds = [s for s in seeds if len(s[1]) < 200]
TOK = re.compile(r'\s+|--[^\n]*|"(?:[^"\\]|\\.)*"|\d+\.\d+|\d+|[A-Za-z_][A-Za-z_0-9]*|=>|\?\?|::\?|::|!=|<=|>=|//|.', re.S)
by_cat = {}
for c, q in seeds: by_cat.setdefault(c, []).append(TOK.findall(q))
idents = {c: sorted({t for q in qs for t in q if re.match(r'[A-Za-z_]', t)}) for c, qs in by_cat.items()}
def sub(c):
    """a balanced fragment of another seed"""
    q = R.choice(by_cat[c])
    opens = [i for i, t in enumerate(q) if t in '([{' ]
    if not opens or R.random() < 0.3: return q
    i = R.choice(opens); depth = 0
    for j in range(i, len(q)):
        if q[j] in ('(', '[', '{'): depth += 1
        elif q[j] in (')', ']', '}'):
            depth -= 1
            if depth == 0: return q[i:j + 1]
    return q
def mutate(c, q):
    q = list(q)
    for _ in range(R.choice([1, 1, 1, 1, 2])):
        if not q: break
        i = R.randrange(len(q)); t = q[i]; r = R.random()
        if re.match(r'[A-Za-z_]', t) and r < 0.45:
            q[i] = R.choice(idents[c] + ['it', 'int', 'list', 'value', 'key', 'x'] * 3)
        elif r < 0.55: q.insert(i + 1, R.choice(['!', '?', ' ?? 0', '.(it)', '.{*}', '.{}', '[true]', ' ?? it', '.(x => x)', '.(it!)', ' | it', '.value', '.key']))
        elif r < 0.62: del q[i]
        elif r < 0.75: q[i:i + 1] = sub(c)
        elif r < 0.82 and t in ('{', '(', '['): q.insert(i + 1, R.choice(['x => ', 'it => ', 'value => ', R.choice(idents[c]) + ' => ']))
        elif r < 0.9: q[i] = R.choice(['{}', '[]', '{*}', 'by: {}', 'into: {}', ', into: {n: count(it)}', ', by: {*}', '1', 'mark', 'int', '"a"', '1.5', 'true'])
        else:
            j = R.randrange(len(q)); q[i], q[j] = q[j], q[i]
    return ''.join(q)
with open(out, 'w') as fh:
    for _ in range(n):
        c = R.choice(list(by_cat))
        fh.write(json.dumps([c, mutate(c, R.choice(by_cat[c]))], ensure_ascii=False) + '\n')
