import sys, json
sys.path.insert(0, "/home/user/nql/python/tools")
import parse_diff as pd
cases=[ # query, fake rust outcome (a bug Rust does not have)
 ("x + order", {"section":"parse error","text":"unexpected token 'order' at line 1, column 5"}),
 ("{notes: 1}", {"section":"parse error","text":"unexpected token 'notes' at line 1, column 2"}),
 ("\"\\x41\"", {"section":"parse error","text":"invalid escape in text literal"}),
 ("\"a\"", {"section":"parse error","text":"invalid character in text literal"}),
 ("x.a.b", {"section":"parse error","text":"expression nested too deeply"}),
 ("((x))::int ?", {"section":"parse error","text":"expression nested too deeply"}),
 ("x::not ]", {"section":"parse error","text":"unexpected token 'not' at line 1, column 4"}),
 ("x ?? true ]", {"section":"parse error","text":"unexpected token 'true' at line 1, column 6"}),
 ("x? and y ]", {"section":"parse error","text":"unexpected token 'and' at line 1, column 4"}),
 ("[1, 99999999999999999999, \"\\x41\"]", {"section":"parse error","text":"integer literal out of range\n\n1 | [1, 9999\n  |  ^"}),
 ("{true: x.1}", {"section":"parse error","text":"unexpected token ')' at line 1, column 11"}),
 ("{true: 1}", {"section":"ast","text":"literal 1 @0:1"}),
 ("f(a: 1, b::c)", {"section":"parse error","text":"unexpected token '::' at line 1, column 10"}),
 ("f(a: [1, b::c])", {"section":"parse error","text":"unexpected token '::' at line 1, column 11"}),
]
qs=[q for q,_ in cases]
py=pd.probe(["uv","run","python","tools/parse_probe.py"], pd.PYTHON_DIR, qs)
for (q,r),p in zip(cases,py):
    print(json.dumps(q),"| py:",p["section"],json.dumps(p["text"].split("\n")[0][:50]),"| fake rs:",json.dumps(r["text"].split("\n")[0]),"=>",pd.classify(q,p,r))
