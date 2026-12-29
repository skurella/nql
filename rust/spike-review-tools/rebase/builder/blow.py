import sys, time
sys.path.insert(0, '/home/user/nql/python'); sys.path.insert(0, '/tmp/claude-0/s/013218108222/scratchpad/r4review')
from nql.planner.parser import Parser
from nql.planner.lqp.builder import Builder
from tests import catalogs as C
cat = C.CATALOGS['university'].build(); P = Parser()
for n in [10, 14, 16, 18, 20]:
    q = '{a: 1}' + ' | {a: it, b: it}' * n
    t = time.time(); b = Builder(cat); b.build(P.parse(q)); print('py', n, round(time.time() - t, 3), flush=True)
