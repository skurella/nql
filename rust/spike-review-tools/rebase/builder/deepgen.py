"""deepgen.py SEED N OUT: postfix chains and nestings around the parser's depth limit (256)."""
import sys, json, random
R = random.Random(int(sys.argv[1]))
POST = ['.a', '[1]', '.(it)', '.{a}', '!', ' ?', '::int', '::?int', '.(x => x)', '[x => true]', '.{x => a}', ' ?? 1', ' + 1', ' | it', '.a.b', '.{a: 1}']
PRE = ['(', '- ', 'not ', 'count(', '[', '{a: ', 'xs.(', 'xs[', 'xs.{a: ', 'f(a: ', '1 + ', 'x | ', 'x ?? ', 'x.(y => ', 'x::']
CLOSE = {'(': ')', 'count(': ')', '[': ']', '{a: ': '}', 'xs.(': ')', 'xs[': ']', 'xs.{a: ': '}', 'f(a: ': ')', 'x.(y => ': ')'}
def q():
    total = R.choice([250, 254, 255, 256, 257, 258, 260, 300, 520])
    s = R.choice(['xs', '(1)', 'x.a', '{a: 1}', '[1]'])
    mode = R.random()
    n = 0
    while n < total:
        k = R.choice([1, 1, 2, 5, 40])
        if mode < 0.4 or (mode < 0.8 and R.random() < 0.5):
            p = R.choice(POST) if R.random() < 0.5 else R.choice(POST[:6])
            s += p * k
        else:
            p = R.choice(PRE)
            s = p * k + s + CLOSE.get(p, '') * k
        n += k
    return s
with open(sys.argv[3], 'w') as f:
    for _ in range(int(sys.argv[2])): f.write(json.dumps(['optional', q()]) + '\n')
