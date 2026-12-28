import json
import sys

from nql.catalog import SchemaCatalog
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import BOOL
from tests.catalogs import _list, _single, _struct
from tests.planner.snapshot import describe


def build():
    c = SchemaCatalog()
    i = _single(INT, optional=False)
    oi = _single(INT, optional=True)
    t = _single(TEXT, optional=False)
    lect = _struct(week=i, n=oi)
    course = _struct(
        title=t,
        lectures=_list(lect, False, element_optional=False),
        marks=_list(INT, False, element_optional=False),
    )
    c.register("ones", i, 1)
    c.register("zero", i, 0)
    c.register("xs", _list(INT, False, element_optional=False), [3, 0, 2])
    c.register("empty", _list(INT, False, element_optional=False), [])
    c.register("fs", _list(FLOAT, False, element_optional=False), [0.0, -0.0, 1.5, 0.0])
    c.register(
        "names", _list(TEXT, False, element_optional=False), ["b", "a", "b", 'é☃😀"\\\n\x7f/']
    )
    c.register(
        "grid", _list(INT, False, False, element_optional=False), [[1], [], [2, 3]]
    )
    c.register(
        "cube",
        _list(INT, False, False, False, element_optional=False),
        [[[1], []], [], [[2, 3]]],
    )
    c.register("courses", _list(course, False, element_optional=False), [
        {"title": "A", "lectures": [{"week": 1, "n": 5}, {"week": 2, "n": None}, {"week": 3, "n": 7}], "marks": [1, 2]},
        {"title": "B", "lectures": [], "marks": []},
        {"title": "C", "lectures": [{"week": 4, "n": None}], "marks": [3, 0, 9]},
    ])
    c.register("people", _list(_struct(name=t, age=oi), False, element_optional=False), [
        {"name": "a", "age": 30}, {"name": "b", "age": None}, {"name": "a", "age": None},
    ])
    return c


if __name__ == "__main__":
    cat = build()
    mode = sys.argv[2]
    for line in open(sys.argv[1]):
        q = line.rstrip("\n")
        if not q:
            continue
        d = describe(q, cat)
        if mode == "plan":
            i = d.index("type:") if "type:" in d else 0
            print("####", q)
            print(d[i:])
        else:
            if "result:\n" in d:
                body = d.split("result:\n", 1)[1]
                print(json.dumps([q, "ok", json.loads(body)], ensure_ascii=True))
            elif "execution error:\n" in d:
                print(json.dumps([q, "err", d.split("execution error:\n", 1)[1].strip()]))
            else:
                print(json.dumps([q, "other", d[-200:]]))
