import sys,re,shutil,subprocess,os
S="python/tests/planner/snapshot/__snapshots__"; O="/tmp/claude-0/s/013218108222/scratchpad/snap_orig"
def run(name,fn,file="test_scalar_expressions.ambr"):
    shutil.rmtree(S); shutil.copytree(O,S)
    p=os.path.join(S,file); t=open(p).read(); t2=fn(t); 
    if t2==t: print(name,"NO CHANGE"); return
    open(p,"w").write(t2)
    r=subprocess.run(["rust/target/release/nql","conformance","--stages","ast"],capture_output=True,text=True)
    print(name,"=>",r.stdout.strip().replace("\n"," | "), r.stderr.strip()[:100], "rc",r.returncode)
def sub1(pat,rep,flags=0): return lambda t: re.sub(pat,rep,t,count=1,flags=flags)
run("trailing space on ast line", sub1(r"(\n    binary_expr [^\n]*)",r"\1 "))
run("span digit", sub1(r"(\n    literal \d+ @\d+:)(\d+)",r"\g<1>999"))
run("leading extra indent", sub1(r"\n    (binary_expr)",r"\n     \1"))
run("delete last ast line", sub1(r"\n      literal [^\n]*\n  type:",r"\n  type:"))
run("blank line appended to ast", sub1(r"\n  type:",r"\n  \n  type:"))
run("True->False", sub1(r"literal True",r"literal False"),"test_values.ambr")
run("text value", sub1(r"literal '([^'\n])",r"literal 'Z\1"),"test_values.ambr")
run("header rename", sub1(r"\n  ast:\n",r"\n  parse error:\n"))
run("caret", sub1(r"(\n      \| +)\^",r"\1^^"),"test_errors.ambr")
run("error message", sub1(r"unexpected token",r"unexpected tokem"),"test_errors.ambr")
run("drop entry", sub1(r"# name: .*?# ---\n","",re.S))
run("ast removed entirely", sub1(r"\n  ast:\n.*?\n  (type|annotation error|unsupported):",r"\n  \1:",re.S))
run("plan line edit (should not matter)", sub1(r"(\n  plan:\n[^\n]*)",r"\1 X"))
run("query whitespace", sub1(r"\n  query: ",r"\n  query:  "))
shutil.rmtree(S); shutil.copytree(O,S)
