"""frames.py BINARY: the stack frame (first `sub $N,%rsp`) of each function, largest first."""
import subprocess, sys, re
out = subprocess.run(['objdump', '-d', '--no-show-raw-insn', '-C', sys.argv[1]], capture_output=True, text=True).stdout
name = None; rows = []
for line in out.split('\n'):
    m = re.match(r'^[0-9a-f]+ <(.*)>:$', line)
    if m: name = m.group(1); seen = False; continue
    m = re.search(r'sub\s+\$0x([0-9a-f]+),%rsp', line)
    if m and name and not seen:
        seen = True; rows.append((int(m.group(1), 16), name))
for v, n in sorted(rows, reverse=True): print(v, n)
