import re, collections, json
from nql.error_format import format_snippet
from nql.span import Span
from tools import parse_diff as pd
from tools.parse_probe import outcome

def tok_err(q, start, tok):
    before = q[:start]; line = before.count("\n") + 1; col = len(before) - (before.rfind("\n") + 1) + 1
    return {"section": "parse error", "text": f"unexpected token {tok!r} at line {line}, column {col}\n\n{format_snippet(Span(start, start+len(tok)), q)}".rstrip("\n")}

hand = ['x.andy', 'x.notes', 'x.a.order', 'rows.(it.trueish)', '{andy: 1}', 'f(andy: 1)', 'andy(1)', 'x | andy => 1', 'x::andy', 'x.{andy}', 'andy',
        'order +', '{notes: 1} +', 'x.android )', 'f(order) ]', '[notes, 1', 'x.(order => order', '1 + trueish +']
for q in hand:
    py = outcome(pd.python_parser(), q)
    m = pd.KEYWORD_PREFIXED.search(q)
    rs = tok_err(q, m.start(), m.group())
    print(f"{q!r:24} py={py['section']:11} {py['text'].splitlines()[0][:45]!r:50} rust(fab)={rs['text'].splitlines()[0]!r} -> {pd.classify(q, py, rs)}")

# Planted bug over generated queries: Rust fails at the first name that starts with a keyword.
queries = pd.generate(40000, 90421)
py = pd.probe(["python", "-m", "tools.parse_probe"], pd.PYTHON_DIR, queries)
rs = pd.probe([str(pd.RUST_BIN), "parse-probe"], pd.ROOT, queries)
WORD = re.compile(r'"(?:[^"\\]|\\.)*"|--[^\r\n]*|(?<![\w.])\d[\w.]*|\w+', re.S)
counts = collections.Counter(); ex = collections.defaultdict(list)
for q, p, r in zip(queries, py, rs):
    if r["section"] == "ast":
        limit = len(q)
    else:
        loc = pd.located(r)
        if loc is None: continue
        limit = pd.offset(q, loc.line, loc.column)
    for m in WORD.finditer(q):
        if m.start() >= limit: break
        if pd.KEYWORD_PREFIXED.fullmatch(m.group()) and m.group().isascii():
            fab = tok_err(q, m.start(), m.group())
            text = pd.literal_rule(p["text"]) if p["section"] == "ast" else p["text"]
            if (p["section"], text) == (fab["section"], fab["text"]): c = "identical"
            else: c = pd.classify(q, p, fab) or "UNCLASSIFIED (reported)"
            counts[(p["section"], c)] += 1
            if len(ex[(p["section"], c)]) < 4: ex[(p["section"], c)].append((q, p["text"].splitlines()[0], fab["text"].splitlines()[0]))
            break
for k, v in counts.most_common(): print(v, k)
for k, v in ex.items():
    if "UNCLASS" in k[1]: continue
    for e in v: print(k, json.dumps(e))
