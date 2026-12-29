"""Fabricated Rust outcomes fed to bucket()."""
from tools import querydiff, parse_diff, rust_diff
from tools.parse_probe import outcome as python_parse
from tools.rust_diff import bucket, expected, needs_parses, OVERFLOW
MAX = "9223372036854775807"
def py(q, cat="casts"): return querydiff.outcome(cat, q)
def like(p, **ch):
    r = list(expected(p))
    for k, v in ch.items(): r[querydiff.OK_PARTS.index(k)] = v
    return r
def show(label, q, p, flags, rs, rs_parse=None, cat="casts"):
    parses = None
    if needs_parses(p, rs):
        parses = (python_parse(querydiff.parser(), q), rs_parse)
    print(f"{label}\n   {q!r} flags={flags}\n   py={querydiff.short(p)}\n   rs={querydiff.short(rs)}\n   => {bucket(q, p, flags, rs, parses, lambda o: querydiff.outcome(cat, o))}")

# B: Rust wraps and the wrapped value happens to equal Python's
q = f"({MAX} + 1) - 1"; p = py(q); show("B wrapping, same value", q, p, ["arithmetic"], like(p))
q = f"({MAX} + 1) * 0"; p = py(q); show("B wrapping, same value", q, p, ["arithmetic"], like(p))
q = f"({MAX} + 1) > 0 or true"; p = py(q); show("B", q, p, ["arithmetic"], like(p))
# A: Rust raises overflow where the error value must not reach the result
q = f"true or ({MAX} + 1 > 0)"; p = py(q); show("A error should not propagate", q, p, ["arithmetic"], like(p, value=OVERFLOW))
q = f"count([{MAX} + 1])"; p = py(q); show("A", q, p, ["arithmetic"], like(p, value=OVERFLOW))
q = f"{{a: {MAX} + 1, b: 1}}.b"; p = py(q); show("A", q, p, ["arithmetic"], like(p, value=OVERFLOW))
# A: overflow in Rust from an operation that stays in range, on a query flagged elsewhere
q = f"{{a: count([{MAX} + 1]), b: {MAX} - 1}}"; p = py(q); show("A unrelated op overflows", q, p, ["arithmetic"], like(p, value=OVERFLOW))
# parse: keyword before ':' then Rust fails later, anywhere, any message
q = "{true: 1, 2 +}"; p = py(q)
for text in ["unexpected token '+' at line 1, column 13", "unexpected end of input at line 7, column 1", "garbage"]:
    show("wrong parse error", q, p, [], ["parse", text], {"section": "parse error", "text": text})
print("renamed python:", querydiff.short(py("{zzz0: 1, 2 +}")))
# text escapes: any of the messages at any place
q = '["\\ud800", 1 +]'; p = py(q); print(querydiff.short(p))
q = '"\\ud800" + 1'; p = py(q)
for text in ["invalid character in text literal", "unsupported escape \\N{...}\n\n1 | zzz"]:
    show("wrong escape error", q, p, [], ["parse", text], {"section": "parse error", "text": text})
# keyword prefix: python parses; rust error must be at the name
q = "1 andy"; p = py(q); text = "unexpected token 'andy' at line 1, column 3\n\nWRONG SNIPPET"
show("wrong snippet", q, p, [], ["parse", text], {"section": "parse error", "text": text})
q = "a => b"; p = py(q); text = "unexpected token '=>' at line 1, column 3\n\nWRONG SNIPPET"
show("wrong snippet", q, p, [], ["parse", text], {"section": "parse error", "text": text})
