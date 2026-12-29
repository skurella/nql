"""Python side: [catalog, query] JSON lines on argv[1] -> one JSON line each on argv[2]."""
import sys, json, dataclasses, re, ast as pyast
sys.path.insert(0, '/home/user/nql/python')
sys.setrecursionlimit(20000)
from tests import catalogs as C
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.lqp.visitor import LQPVisitor
from nql.planner.parser import Parser
from nql.planner import ast
from nql.errors import AnnotationError, UnsupportedError, ParseError

parser = Parser()
CATS = {}
def cat(name):
    if name not in CATS:
        if name == 'hidden':
            sys.path.insert(0, '/tmp/claude-0/s/013218108222/scratchpad/r4review')
            import hidden_catalog
            CATS[name] = hidden_catalog.build()
        else:
            CATS[name] = C.CATALOGS[name].build()
    return CATS[name]

class Post(LQPVisitor[None]):
    def __init__(self, b):
        super().__init__(); self.b = b; self.out = []; self.order = {}
    def visit_node(self, node, slots):
        s = self.b.source_span(node)
        self.out.append([s.start, s.end] if s is not None else None); self.order[id(node)] = len(self.order)

def walk(node, b, out, order):
    if isinstance(node, ast.Node):
        if id(node) in b._built:
            out.append([type(node).__name__, node.span.start, node.span.end, TypeFormatter().format(b._built[id(node)].output_type), order.get(id(b._built[id(node)]), -1)])
        for f in dataclasses.fields(node):
            walk(getattr(node, f.name), b, out, order)
    elif isinstance(node, (list, tuple)):
        for x in node: walk(x, b, out, order)

LIT = re.compile(r'^(\s*%\d+ = (?:literal|scan) )(.*)( : [^\'"]*)$')
def norm_line(line):
    m = LIT.match(line)
    if not m: return line
    v = m.group(2)
    if v in ('True', 'False'): v = v.lower()
    elif v[:1] in '\'"':
        try: v = json.dumps(pyast.literal_eval(v), ensure_ascii=False)
        except Exception: pass
    return m.group(1) + v + m.group(3)

def one(catalog, source):
    try:
        node = parser.parse(source)
    except ParseError as e:
        return {'err': ['parse', str(e.args[0]), e.span.start, e.span.end]}
    b = Builder(cat(catalog))
    try:
        plan = b.build(node)
    except UnsupportedError as e:
        return {'err': ['unsupported', str(e.args[0]), e.span.start, e.span.end]}
    except AnnotationError as e:
        return {'err': ['annotation', str(e.args[0]), e.span.start, e.span.end]}
    tf = TypeFormatter()
    text = '\n'.join(norm_line(l) for l in format_lqp(plan, type_formatter=tf).split('\n'))
    ty = tf.format(plan.output_type)
    p = Post(b); p.visit(plan)
    tys = []; walk(node, b, tys, p.order); tys.sort()
    return {'type': ty, 'plan': text, 'spans': p.out, 'types': tys}

if __name__ == '__main__':
    with open(sys.argv[2], 'w') as out:
        for l in open(sys.argv[1]):
            if not l.strip(): continue
            catalog, source = json.loads(l)
            try:
                r = one(catalog, source)
            except BaseException as e:
                r = {'panic': f'{type(e).__name__}: {e}'}
            out.write(json.dumps(r, ensure_ascii=False) + '\n')
