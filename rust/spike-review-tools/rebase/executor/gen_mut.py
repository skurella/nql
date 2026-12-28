"""Random values through Python's executor helpers; one JSON case per line."""
import json, random, sys
from nql.exec import executor as ex
from nql.values import ErrorValue, first_error

rng = random.Random(int(sys.argv[1]))
N = int(sys.argv[2])
ERR = 0

def err():
    global ERR
    ERR += 1
    return ErrorValue(f"e{ERR}")

def leaf(kind):
    r = rng.random()
    if kind == 'bool':
        return rng.random() < 0.5
    if kind == 'int':
        return rng.randint(0, 2)
    if kind == 'float':
        return rng.choice([0.0, -0.0, float('nan'), 1.5, float('inf')])
    if kind == 'struct':
        return {'a': maybe(lambda: rng.randint(0, 2)), 'b': maybe(lambda: rng.choice(['x', 'y'])), 'c': maybe(lambda: [maybe(lambda: rng.randint(0, 1)) for _ in range(rng.randint(0, 2))])}
    if kind == 'key':
        return {'k': maybe(lambda: rng.choice([0, 1])), 'f': maybe(lambda: rng.choice([0.0, -0.0, 2.5])), 'l': maybe(lambda: [maybe(lambda: rng.choice(['p','q'])) for _ in range(rng.randint(0, 2))], pe=0.02)}
    if kind == 'list':
        return [maybe(lambda: rng.randint(0, 2)) for _ in range(rng.randint(0, 3))]
    raise AssertionError(kind)

PN, PE = 0.12, 0.08
def maybe(make, pn=None, pe=None):
    r = rng.random()
    pn = PN if pn is None else pn
    pe = PE if pe is None else pe
    if r < pn: return None
    if r < pn + pe: return err()
    return make()

def shape(depth):
    """A nest of lengths (with null/error lists) `depth` levels deep."""
    if depth == 0:
        return 'row'
    r = rng.random()
    if r < 0.1: return None
    if r < 0.17: return 'err'
    return [shape(depth - 1) for _ in range(rng.randint(0, 3))]

def fill(sh, make, agree=0.85):
    """A value over shape `sh`; null/error lists are sometimes this value's own."""
    if sh == 'row':
        return make()
    if sh is None:
        return None if rng.random() < agree else err()
    if sh == 'err':
        return err() if rng.random() < agree else None
    if rng.random() > 0.93:
        return rng.choice([None, err()])
    return [fill(s, make, agree) for s in sh]

def enc(v):
    if v is None: return None
    if isinstance(v, ErrorValue): return {'e': v.message}
    if isinstance(v, bool): return {'b': v}
    if isinstance(v, int): return {'i': v}
    if isinstance(v, float): return {'f': str(__import__('struct').unpack('<Q', __import__('struct').pack('<d', v))[0])}
    if isinstance(v, str): return {'s': v}
    if isinstance(v, list): return {'l': [enc(x) for x in v]}
    if isinstance(v, dict): return {'S': [enc(x) for x in v.values()]}
    raise AssertionError(v)

def deeper(make, extra):
    def m():
        if extra == 0: return make()
        return maybe(lambda: [deeper(make, extra - 1)() for _ in range(rng.randint(0, 3))])
    return m

def case():
    op = rng.choice(['project', 'lift', 'filter', 'group', 'flatten', 'field', 'coalesce', 'has', 'assert', 'present2', 'struct', 'listlit', 'agg'])
    d = rng.randint(0, 3)
    sh = shape(d)
    if op == 'project':
        a = fill(sh, lambda: maybe(lambda: leaf('struct'), 0.3, 0.2)); b = fill(sh, deeper(lambda: maybe(lambda: leaf('int')), rng.randint(0, 1)))
        return op, [d], [a, b], lambda: ex._project(a, b, d)
    if op == 'lift':
        z = rng.randint(0, d); bd = rng.randint(0, 2)
        a = fill(sh, deeper(lambda: maybe(lambda: leaf('int')), rng.randint(0, 1)))
        # donor: the same first z levels, then bd more of its own (and maybe more below)
        def cut(s, n):
            if n == 0: return 'row'
            if not isinstance(s, list): return s
            return [cut(x, n - 1) for x in s]
        zsh = cut(sh, z)
        a = fill(zsh, deeper(lambda: maybe(lambda: leaf('int')), d - z))
        donor = fill(zsh, deeper(lambda: maybe(lambda: leaf('int')), bd + rng.randint(0, 1)))
        return op, [z, bd], [a, donor], lambda: ex._lift(a, donor, z, bd)
    if op == 'filter':
        d = rng.randint(0, 2); sh = shape(d + 1)
        def pair_fill(s, lvl):
            # element lists and predicate lists of one length
            if lvl == 0:
                r = rng.random()
                if s is None or s == 'err' or r < 0.1:
                    return rng.choice([(None, None), (None, [True]), ([1], None), (err(), err()), (err(), None), (None, err()), ([1, 2], err()), (err(), [True, False])])
                n = len(s)
                els = [maybe(deeper(lambda: leaf('int'), rng.randint(0, 1))) for _ in range(n)]
                keeps = [maybe(lambda: leaf('bool'), 0.0, 0.1) for _ in range(n)]
                return els, keeps
            if not isinstance(s, list):
                v = None if s is None else err()
                return rng.choice([(v, v), (v, v), (None, err()), (err(), None)])
            ps = [pair_fill(x, lvl - 1) for x in s]
            return [p[0] for p in ps], [p[1] for p in ps]
        a, b = pair_fill(sh, d)
        return op, [d], [a, b], lambda: ex._filter(a, b, d)
    if op == 'group':
        d = rng.randint(0, 2); sh = shape(d + 1)
        def pair_fill(s, lvl):
            if lvl == 0:
                r = rng.random()
                if s is None or s == 'err' or r < 0.1:
                    return rng.choice([(None, None), (None, [{'k': 1, 'f': 0.0, 'l': None}]), (err(), err()), (err(), None), (None, err()), ([], err()), (err(), [])])
                n = len(s) + rng.randint(0, 3)
                pe = rng.choice([0.0, 0.0, 0.03])
                rows = [maybe(lambda: leaf('struct'), 0.0, 0.15) for _ in range(n)]
                keys = [maybe(lambda: {k: (v if rng.random() > pe else err()) for k, v in leaf('key').items()}, 0.0, pe) for _ in range(n)]
                # keys' nulls/errors inside: thin them so groups form
                return rows, keys
            if not isinstance(s, list):
                v = None if s is None else err()
                return rng.choice([(v, v), (v, v), (None, err()), (err(), None)])
            ps = [pair_fill(x, lvl - 1) for x in s]
            return [p[0] for p in ps], [p[1] for p in ps]
        global PE
        old = PE; PE = 0.01
        a, b = pair_fill(sh, d)
        PE = old
        dropped = rng.choice([[], ['a'], ['b', 'c'], ['a', 'b', 'c'], ['b']])
        return op, [d, [i for i, n in enumerate('abc') if n not in dropped]], [a, b], lambda: ex._group_by(a, b, frozenset(dropped), d)
    if op == 'flatten':
        c = rng.randint(0, 2); n = rng.randint(1, 3)
        a = fill(shape(c), deeper(lambda: maybe(lambda: leaf('int')), n))
        return op, [c, c + n], [a], lambda: ex._flatten(a, c, c + n)
    if op == 'field':
        a = fill(sh, lambda: maybe(lambda: leaf('struct'), 0.2, 0.2))
        name = rng.choice('abc')
        return op, [d, 'abc'.index(name)], [a], lambda: ex._field_access(a, name, d)
    if op in ('coalesce', 'present2'):
        a = fill(sh, deeper(lambda: maybe(lambda: leaf('int'), 0.3, 0.2), rng.randint(0, 1)), 0.6)
        b = fill(sh, deeper(lambda: maybe(lambda: leaf('int'), 0.3, 0.2), rng.randint(0, 1)), 0.6)
        if op == 'coalesce':
            return op, [d], [a, b], lambda: ex._apply_per_row(d, ex._coalesce, a, b)
        return op, [d], [a, b], lambda: ex._apply_per_row(d, lambda *xs: list(xs), a, b, skip_nulls_and_errors=True)
    if op in ('has', 'assert'):
        a = fill(sh, deeper(lambda: maybe(lambda: leaf('int'), 0.3, 0.2), rng.randint(0, 1)))
        f = ex._has_value if op == 'has' else ex._assert_present
        return op, [d], [a], lambda: ex._apply_per_row(d, f, a)
    if op in ('struct', 'listlit'):
        cols = [fill(sh, deeper(lambda: maybe(lambda: leaf('int'), 0.3, 0.2), rng.randint(0, 1)), 0.6) for _ in range(rng.randint(1, 3))]
        if op == 'struct':
            return op, [d], cols, lambda: ex._struct({f'n{i}': c for i, c in enumerate(cols)}, d)
        return op, [d], cols, lambda: ex._apply_per_row(d, ex._list_of, *cols)
    if op == 'agg':
        # the fold with a kernel that returns its elements, with and without takes_error_elements
        takes = rng.random() < 0.5
        a = fill(sh, lambda: maybe(lambda: [maybe(deeper(lambda: leaf('int'), rng.randint(0, 1))) for _ in range(rng.randint(0, 3))]))
        class D: takes_error_elements = takes
        class Sig:
            declared_by = D
            apply = staticmethod(lambda xs: list(xs))
        return op, [d, takes], [a], lambda: ex._aggregate(a, Sig, d)

MUT = len(sys.argv) > 3
def mutate(args):
    # in place: drop an element, or swap one for null / a scalar / a list / an error
    spots = []
    def walk(v):
        if isinstance(v, list):
            spots.append(v)
            for x in v: walk(x)
        elif isinstance(v, dict):
            for x in v.values(): walk(x)
    for a in args: walk(a)
    spots = [s for s in spots if s]
    if not spots: return
    s = rng.choice(spots); i = rng.randrange(len(s))
    r = rng.random()
    if r < 0.35: del s[i]
    elif r < 0.55: s[i] = None
    elif r < 0.7: s[i] = 7
    elif r < 0.85: s[i] = [s[i]]
    else: s[i] = err()
out = sys.stdout
for _ in range(N):
    op, params, args, run = case()
    if MUT:
        mutate(args)
    try:
        result = run()
        fe = first_error(result)
        rec = {'op': op, 'p': params, 'a': [enc(x) for x in args], 'r': enc(result), 'fe': fe.message if fe else None}
    except (AssertionError, ValueError, KeyError, TypeError) as e:
        rec = {'op': op, 'p': params, 'a': [enc(x) for x in args], 'panic': type(e).__name__}
    out.write(json.dumps(rec) + '\n')
