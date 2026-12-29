"""gen.py SEED N OUT: random queries biased to optionals, groups with into:, binders that shadow,
types as values, {} structs, argument errors. One [catalog, query] JSON per line."""
import sys, json, random
seed, n, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
R = random.Random(seed)
TABLES = {
 'university': ['students', 'courses', 'results', 'degrees', 'term', 'department', 'grading', 'staff'],
 'optional': ['mark', 'five', 'price', 'flag', 'r', 's', 'rows', 'marks', 'xs', 'ys', 'grid', 'opt_rows', 'nested', 'deep', 'transcript', 'transcripts', 'customer', 'people'],
 'casts': ['rows', 'big', 'zs', 'zn', 'ys', 'xss', 'posts', 'visits'],
}
FIELDS = {
 'university': ['name', 'cohort', 'title', 'staff_name', 'lectures', 'labs', 'week', 'room', 'student_name', 'course_title', 'grade', 'years', 'year', 'modules', 'code', 'credits', 'weeks'],
 'optional': ['f', 'g', 'marks', 'k', 'address', 'city', 'name', 'age', 'scores'],
 'casts': ['name', 'mark', 'weight', 'bonus', 'code', 'title', 'tags', 'id', 'a', 'b', 'c'],
}
EXTRA = ['it', 'x', 'y', 'int', 'list', 'text', 'value', 'key', 'n', 'nope', 'and', 'type', 'bool', 'float']
OPS = ['+', '-', '*', '/', '=', '!=', '<', '>', 'and', 'or', '//', '%', '<=']
AGG = ['count', 'sum', 'min', 'max', 'avg', 'single', 'any', 'all', 'flatten', 'has_value', 'group', 'list', 'nope', 'and']
def name(c, binders):
    r = R.random()
    if r < 0.35: return R.choice(FIELDS[c])
    if r < 0.6: return R.choice(TABLES[c])
    if r < 0.8 and binders: return R.choice(binders)
    return R.choice(EXTRA)
def binder(binders, c):
    if R.random() < 0.35:
        b = R.choice(['x', 'y', 'it', 'value', R.choice(FIELDS[c]), R.choice(TABLES[c]), 'int'])
        return b + ' => ', binders + [b]
    return '', binders
def lit():
    return R.choice(['1', '2', '1.5', '"a"', 'true', 'false', '0'])
def struct(c, d, b, allow_binder=True):
    pre, b2 = binder(b, c) if allow_binder else ('', b)
    fs = []
    for _ in range(R.choice([0, 1, 1, 2, 2, 3])):
        r = R.random()
        if r < 0.2: fs.append('*')
        elif r < 0.5: fs.append(name(c, b2))
        else: fs.append(R.choice(['a', 'b', 'n', 'value', 'key', 'int', 'x'] + FIELDS[c][:4]) + ': ' + expr(c, d - 1, b2))
    return '{' + pre + ', '.join(fs) + '}'
def expr(c, d, b):
    if d <= 0:
        return R.choice([name(c, b), name(c, b), lit()])
    r = R.random()
    if r < 0.12: return name(c, b)
    if r < 0.16: return lit()
    if r < 0.30:
        return expr(c, d - 1, b) + '.' + R.choice(FIELDS[c])
    if r < 0.40:
        pre, b2 = binder(b, c)
        return expr(c, d - 1, b) + '.(' + pre + expr(c, d - 1, b2) + ')'
    if r < 0.48:
        return expr(c, d - 1, b) + '.' + struct(c, d, b)
    if r < 0.55:
        pre, b2 = binder(b, c)
        return expr(c, d - 1, b) + '[' + pre + expr(c, d - 1, b2) + ']'
    if r < 0.63:
        return '(' + expr(c, d - 1, b) + ' ' + R.choice(OPS) + ' ' + expr(c, d - 1, b) + ')'
    if r < 0.66:
        return R.choice(['-', 'not ']) + expr(c, d - 1, b)
    if r < 0.72:
        return '(' + expr(c, d - 1, b) + ' ?? ' + expr(c, d - 1, b) + ')'
    if r < 0.77:
        return expr(c, d - 1, b) + '!'
    if r < 0.80:
        return expr(c, d - 1, b) + '?'
    if r < 0.85:
        return '[' + ', '.join(expr(c, d - 1, b) for _ in range(R.choice([0, 1, 2, 2, 3]))) + ']'
    if r < 0.88:
        return struct(c, d, b, allow_binder=R.random() < 0.1)
    if r < 0.91:
        pre, b2 = binder(b, c)
        return '(' + expr(c, d - 1, b) + ' | ' + pre + expr(c, d - 1, b2) + ')'
    f = R.choice(AGG + ['group'] * 6)
    args = [expr(c, d - 1, b) for _ in range(R.choice([0, 1, 1, 1, 1, 1, 1, 2]))]
    if f == 'group' or R.random() < 0.05:
        for nm in R.sample(['by', 'into', 'by', 'bye', 'input', 'operand'], R.choice([0, 1, 1, 2, 2, 2, 3])):
            v = struct(c, d, b) if R.random() < 0.9 else expr(c, d - 1, b)
            args.append(nm + ': ' + v)
        if R.random() < 0.05: R.shuffle(args)
    return f + '(' + ', '.join(args) + ')'
with open(out, 'w') as fh:
    for i in range(n):
        c = R.choice(['university', 'optional', 'optional', 'casts'])
        fh.write(json.dumps([c, expr(c, R.choice([2, 3, 3, 4]), [])]) + '\n')
