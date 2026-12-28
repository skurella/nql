import json, sys
sys.path.insert(0, '.'); sys.path.insert(0,'tools')
sys.setrecursionlimit(100000)
import querydiff
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.tooling.plan_graph import lqp_graph
from nql.tooling.type_spans import typed_spans
from nql.tooling.schema_display import describe_schema
from nql.errors import NqlError
d=lambda v: json.dumps(v, ensure_ascii=False, separators=(',',':'))
out=open(sys.argv[2],'w')
cats={c: querydiff.build_catalog(c) for c in ("casts","optional","university")}
for c in ("casts","optional","university"):
    out.write(d(["schema",c,describe_schema(cats[c])])+"\n")
for catalog, query in json.load(open(sys.argv[1])):
    schema=cats[catalog]
    try:
        node=querydiff.parser().parse(query)
        b=Builder(schema); root=b.build(node)
    except NqlError:
        out.write("null\n"); continue
    f=TypeFormatter()
    hovers=[[s.start,s.end,f.format(t)] for s,t in typed_spans(node,b)]
    out.write(d({"hovers":hovers,"graph":lqp_graph(root, source_span=b.source_span)})+"\n")
