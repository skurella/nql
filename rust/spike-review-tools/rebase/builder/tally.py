import json, collections, sys
c = collections.Counter(); ex = {}
qs = [json.loads(l) for l in open(sys.argv[1])]
for q, l in zip(qs, open(sys.argv[2])):
    r = json.loads(l)
    k = 'panic: ' + r['panic'][:110] if 'panic' in r else ('err ' + r['err'][0] + ': ' + r['err'][1][:34] if 'err' in r else 'built')
    c[k] += 1; ex.setdefault(k, q[1])
for k, v in c.most_common(12): print(v, k)
for k in ex:
    if k.startswith('panic'): print('PANIC', k, '\n   ', ex[k][:150], '...', ex[k][-60:], len(ex[k]))
