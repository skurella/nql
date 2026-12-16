import sys, json, dataclasses, multiprocessing, signal
sys.path.insert(0, '/home/user/nql/python')
sys.setrecursionlimit(100000)
from tests.planner.snapshot import describe, _parser
from tests import catalogs as C
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.lqp.visitor import LQPVisitor
from nql.planner import ast
from nql.errors import AnnotationError, UnsupportedError, ParseError

CATS = {}
def cat(name):
    if name not in CATS:
        CATS[name] = {'university': C.build_university_catalog, 'optional': C.build_optional_catalog, 'casts': C.build_casts_catalog}[name]()
    return CATS[name]

class Post(LQPVisitor[None]):
    def __init__(self, b):
        super().__init__(); self.b = b; self.out = []
    def visit_node(self, node, slots):
        s = self.b.source_span(node)
        self.out.append([s.start, s.end] if s is not None else [999999, 999999])

def walk(node, b, out):
    if isinstance(node, ast.Node):
        if id(node) in b._built:
            out.append([type(node).__name__, node.span.start, node.span.end, TypeFormatter().format(b._built[id(node)].output_type)])
        for f in dataclasses.fields(node):
            walk(getattr(node, f.name), b, out)
    elif isinstance(node, list):
        for x in node: walk(x, b, out)

class TO(BaseException): pass
def alarm(*a): raise TO()

def one(item):
    catalog, source = item
    signal.signal(signal.SIGALRM, alarm); signal.alarm(20)
    try:
        try:
            text = describe(source, cat(catalog))
        except TO:
            text = 'TIMEOUT'
        except BaseException as e:
            text = f'EXC {type(e).__name__}: {e}'
        spans, tys = [], []
        try:
            node = _parser.parse(source)
            b = Builder(cat(catalog))
            plan = b.build(node)
            p = Post(b); p.visit(plan); spans = p.out
            walk(node, b, tys); tys.sort()
        except (ParseError, AnnotationError, UnsupportedError):
            pass
        except TO:
            pass
        except BaseException as e:
            spans = [f'EXC {type(e).__name__}']
    finally:
        signal.alarm(0)
    return json.dumps({'text': text, 'spans': spans, 'types': tys})

if __name__ == '__main__':
    items = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
    with multiprocessing.Pool(8) as pool:
        res = pool.map(one, items, chunksize=50)
    open(sys.argv[2], 'w').write('\n'.join(res) + '\n')
