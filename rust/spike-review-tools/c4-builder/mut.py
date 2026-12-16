import sys, json, random, dataclasses
sys.path.insert(0, '/home/user/nql/python')
from nql.planner.parser import Parser
from nql.planner import ast
from nql.errors import ParseError
P = Parser()
seed = int(sys.argv[1]); count = int(sys.argv[2])
rnd = random.Random(seed)
corpus = json.load(open('/home/user/nql/rust/corpus/corpus.json'))
bycat = {}
for fam in corpus['families']:
    if fam['catalog'] == 'sample': continue
    bycat.setdefault(fam['catalog'], set()).update(fam['queries'])
gen = json.load(open(S_GEN)) if (S_GEN := '/tmp/claude-0/s/013218108222/scratchpad/faith/gen.json') else []
for c, q in rnd.sample(gen, 1500): bycat[c].add(q)
for extra in sys.argv[3:]:
    for l in open(extra):
        c, q = json.loads(l)
        if 'big' not in q and rnd.random() < 0.5: bycat[c].add(q)
def nodes(n, out, kinds=(ast.Node,)):
    if isinstance(n, ast.Node):
        out.append(n)
        for f in dataclasses.fields(n): nodes(getattr(n, f.name), out)
    elif isinstance(n, list):
        for x in n: nodes(x, out)
EXPR = (ast.Literal, ast.Struct, ast.ListLiteral, ast.Dot, ast.Bracket, ast.BinaryExpr, ast.UnaryExpr, ast.Call, ast.NameRef, ast.Pipe, ast.Coalesce, ast.AssertPresent)
frags = {}
parsed = {}
for c, qs in bycat.items():
    frags[c] = []; parsed[c] = []
    for q in sorted(qs):
        try: t = P.parse(q)
        except Exception: continue
        ns = []; nodes(t, ns)
        ex = [n for n in ns if isinstance(n, EXPR)]
        parsed[c].append((q, ex))
        for n in ex:
            frags[c].append(q[n.span.start:n.span.end])
        # struct fragments / binder-y fragments
BINDERS = ['x => ', 'c => ', 'it => ', 'grade => ', 'value => ']
out = set()
while len(out) < count:
    c = rnd.choice(list(parsed))
    q, ex = rnd.choice(parsed[c])
    r = rnd.random()
    n = rnd.choice(ex)
    if r < 0.6:
        f = rnd.choice(frags[c])
        if rnd.random() < 0.3: f = '(' + f + ')'
        new = q[:n.span.start] + f + q[n.span.end:]
    elif r < 0.7:
        op = rnd.choice(['!', ' ?? 0', ' ?? ' + rnd.choice(frags[c]), '.{*}', '.(it)', '[true]', ' | it', ' | {*}', '.{' + rnd.choice(BINDERS) + '*}', ' | ' + rnd.choice(BINDERS) + rnd.choice(frags[c]), '[' + rnd.choice(BINDERS) + rnd.choice(frags[c]) + ']', '.(' + rnd.choice(BINDERS) + rnd.choice(frags[c]) + ')', '.' + rnd.choice(frags[c])])
        new = q[:n.span.end] + op + q[n.span.end:]
    elif r < 0.8:
        fn = rnd.choice(['count', 'sum', 'flatten', 'group', 'has_value', 'single', 'avg', 'min', 'max', 'nope'])
        extra = rnd.choice(['', '', '', ', by: {' + rnd.choice(frags[c]) + '}', ', into: {n: ' + rnd.choice(frags[c]) + '}', ', by: {*}, into: {*}', ', by: ' + rnd.choice(frags[c]), ', into: {' + rnd.choice(BINDERS) + '*, n: count(it)}', ', by: {' + rnd.choice(BINDERS) + rnd.choice(frags[c]) + '}', ', ' + rnd.choice(frags[c]), ', by: {}, by: {}', ', foo: 1'])
        new = q[:n.span.start] + fn + '(' + q[n.span.start:n.span.end] + extra + ')' + q[n.span.end:]
    elif r < 0.9:
        f = rnd.choice(frags[c])
        w = rnd.choice(['{a: %s, b: %s}', '{%s, *, z: %s}', '[%s, %s]', '(%s) + (%s)', '(%s) = (%s)', '(%s) and (%s)', '(%s) ?? (%s)', '{*, v: %s, w: %s}', '(%s).{*, q: %s}', '(%s)[%s]', '(%s) | (%s)', '(%s).(%s)'])
        new = q[:n.span.start] + (w % (q[n.span.start:n.span.end], f)) + q[n.span.end:]
    else:
        # two mutations: replace with fragment from other catalog's names
        oc = rnd.choice(list(parsed))
        f = rnd.choice(frags[oc])
        new = q[:n.span.start] + f + q[n.span.end:]
    try: P.parse(new)
    except ParseError: continue
    except RecursionError: continue
    if len(new) < 400: out.add((c, new))
for item in sorted(out): print(json.dumps(item))
