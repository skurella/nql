#!/bin/sh
# run.sh queries.jsonl : runs both sides and compares
D=/tmp/claude-0/s/013218108222/scratchpad/r4review
/home/user/nql/python/.venv/bin/python $D/pyside.py $1 $1.py &
$D/tool/target/debug/r4tool < $1 > $1.rs
wait
/home/user/nql/python/.venv/bin/python $D/cmp.py $1 $1.py $1.rs $2
