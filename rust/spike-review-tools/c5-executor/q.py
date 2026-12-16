import sys
from tests.planner.snapshot import describe
from tests.catalogs import build_university_catalog, build_optional_catalog, build_casts_catalog

cats = {'u': build_university_catalog(), 'o': build_optional_catalog(), 'c': build_casts_catalog()}
for line in open(sys.argv[1]):
    line = line.rstrip('\n')
    if not line:
        continue
    k, q = line.split(' ', 1)
    print('#### ', k, q)
    d = describe(q, cats[k])
    i = d.index('type:') if 'type:' in d else 0
    print(d[i:])
