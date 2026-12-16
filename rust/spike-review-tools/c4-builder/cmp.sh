#!/bin/bash
S=/tmp/claude-0/s/013218108222/scratchpad/faith
q=$1
(cd /home/user/nql/python && uv run python $S/pybatch.py $q $q.py.out 2>&1 | grep -v UV_NATIVE)
$S/rs/target/release/nql batch < $q > $q.rs.out
python3 -c "
import json,sys
q=sys.argv[1]
items=[json.loads(l) for l in open(q) if l.strip()]
py=[json.loads(l) for l in open(q+'.py.out')]
for it,p in zip(items,py): print(json.dumps([it[1],p['text']]))
" $q | $S/rs/target/release/nql rules > $q.py.ruled
python3 $S/cmp.py $q ${2:-6}
