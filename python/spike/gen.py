"""Random NQL queries over the test catalog: scope-directed generation,
then annotate-and-keep.

The generator tracks a light type model (scalar kinds, tables and structs
with their fields) and a scope of frames, so names usually resolve: row
fields of the innermost input, fields of enclosing inputs (which the
builder lifts), catalog tables. A query is kept if it parses, annotates and
has at least `min_nodes` LQP nodes; most queries that fail at execution are
dropped, some kept to check the optimizer adds no errors. Deterministic for
a seed.
"""

from __future__ import annotations

import random
import sys
from dataclasses import dataclass, field

from nql.errors import AnnotationError, ParseError
from nql.planner.annotator import Annotator
from nql.planner.parser import Parser
from spike.harness import CATALOG


@dataclass
class T:
    """A table (`many`) or struct of `fields`."""

    fields: dict[str, Kind]
    many: bool = True


type Kind = str | T  # "int" | "text" | "bool" | "float" | T


def _catalog() -> dict[str, Kind]:
    lectures = T({"week": "int", "title": "text"})
    labs = T({"week": "int", "room": "text"})
    modules = T({"code": "text", "credits": "int"})
    years = T({"year": "int", "modules": modules})
    return {
        "students": T({"name": "text", "cohort": "int"}),
        "staff": T({"name": "text", "title": "text"}),
        "courses": T({"title": "text", "staff_name": "text", "lectures": lectures, "labs": labs}),
        "results": T({"student_name": "text", "course_title": "text", "grade": "int"}),
        "degrees": T({"name": "text", "years": years}),
        "department": "text",
        "term": T({"name": "text", "weeks": "int"}, many=False),
        "grading": T({"pass_mark": "int", "distinction_mark": "int"}, many=False),
    }


CATALOG_KINDS = _catalog()
LITS = {
    "int": ["0", "1", "2", "3", "90", "2024", "-5", "1" + "0" * 320],
    "text": ['"Ada"', '"Mead"', '"Layout"', '"VLSI Design"'],
    "bool": ["true", "false"],
    "float": ["1.5", "0.5"],
}


@dataclass
class Scope:
    frames: list[dict[str, Kind]] = field(default_factory=list)  # innermost last

    def push(self, frame: dict[str, Kind]) -> Scope:
        return Scope([*self.frames, frame])

    def names(self, pred: object) -> list[tuple[str, Kind, int]]:
        """Visible names whose kind satisfies pred, with frame distance
        (0 = innermost); inner frames shadow outer ones."""
        seen: set[str] = set()
        out = []
        all_frames = [*self.frames[::-1], CATALOG_KINDS]
        for distance, frame in enumerate(all_frames):
            for name, kind in frame.items():
                if name in seen:
                    continue
                seen.add(name)
                if pred(kind):  # type: ignore[operator]
                    out.append((name, kind, distance))
        return out


class Gen:
    def __init__(self, seed: int) -> None:
        self.r = random.Random(seed)
        self.n = 0

    def fresh(self) -> str:
        self.n += 1
        return f"f{self.n}"

    def pick_name(self, scope: Scope, pred: object) -> tuple[str, Kind] | None:
        names = scope.names(pred)
        if not names:
            return None
        # Prefer inner frames.
        weights = [4.0 if d == 0 else (3.0 if d < len(scope.frames) else 0.7) for _, _, d in names]
        name, kind, _ = self.r.choices(names, weights)[0]
        return name, kind

    # --- tables ---

    def table(self, scope: Scope, d: int) -> tuple[str, T]:
        found = self.pick_name(scope, lambda k: isinstance(k, T) and k.many)
        if d <= 0 or self.r.random() < 0.25:
            assert found is not None
            name, kind = found
            assert isinstance(kind, T)
            return name, kind
        base, kind = self.table(scope, d - 1)
        row = scope.push(dict(kind.fields))
        r = self.r.random()
        if r < 0.3:
            return f"{base}[{self.pred(row, d - 1)}]", kind
        if r < 0.55:
            text, fields = self.items(row, d - 1)
            return f"{base}.{{{text}}}", T(fields)
        if r < 0.7:
            nested = [n for n, k in kind.fields.items() if isinstance(k, T) and k.many]
            if nested:
                n = self.r.choice(nested)
                inner = kind.fields[n]
                assert isinstance(inner, T)
                return f"{base}.{n}", inner
            return f"{base}[{self.pred(row, d - 1)}]", kind
        if r < 0.85:
            text, keys = self.items(row, d - 1, allow_star=False, max_items=2)
            value = T({n: k for n, k in kind.fields.items() if n not in keys})
            return f"group({base}, by: {{{text}}})", T({**keys, "value": value})
        return f"({base} | it)", kind

    # --- projection items ---

    def items(
        self, scope: Scope, d: int, allow_star: bool = True, max_items: int = 3
    ) -> tuple[str, dict[str, Kind]]:
        parts: list[str] = []
        fields: dict[str, Kind] = {}
        row = scope.frames[-1] if scope.frames else {}
        for _ in range(self.r.randint(1, max_items)):
            r = self.r.random()
            if r < 0.3 and row:
                name = self.r.choice(list(row))
                if name in fields:
                    continue
                parts.append(name)
                fields[name] = row[name]
            elif r < 0.35 and allow_star and row:
                if any(n in fields for n in row):
                    continue
                parts.append("*")
                fields.update(row)
            else:
                name = self.fresh()
                text, kind = self.value(scope, d)
                parts.append(f"{name}: {text}")
                fields[name] = kind
        return ", ".join(parts), fields

    def value(self, scope: Scope, d: int) -> tuple[str, Kind]:
        row = scope.frames[-1] if scope.frames else {}
        nested = [n for n, k in row.items() if isinstance(k, T) and k.many]
        if nested and d > 0 and self.r.random() < 0.25:
            # A projection over a nested list of the row: its items can read
            # the enclosing row's fields, which the builder lifts (zip_depth > 0).
            name = self.r.choice(nested)
            inner = row[name]
            assert isinstance(inner, T)
            row_scope = scope.push(dict(inner.fields))
            if self.r.random() < 0.4:
                # A filtered nested list: restricting the enclosing rows later
                # must keep this filter's alignment.
                return f"{name}[{self.pred(row_scope, d - 1)}]", inner
            text, fields = self.items(row_scope, d - 1)
            return f"{name}.{{{text}}}", T(fields)
        r = self.r.random()
        if d > 0 and r < 0.06:
            # A projection over a value projection.
            table, t = self.table(scope, d - 1)
            ints = [n for n, k in t.fields.items() if k == "int"]
            if ints:
                col = self.fresh()
                return f"{table}.({self.r.choice(ints)} + 1).{{{col}: it}}", T({col: "int"})
        if d > 0 and r < 0.12:
            # A struct literal read back by field.
            text, fields = self.items(scope, d - 1, allow_star=False, max_items=2)
            name = self.r.choice(list(fields))
            kind = fields[name]
            return f"{{{text}}}.{name}", kind
        if r < 0.55 or d <= 0:
            kind = self.r.choice(["int", "int", "text", "bool", "float"])
            return self.scalar(kind, scope, d), kind
        if r < 0.85:
            return self.table(scope, d - 1)
        text, fields = self.items(scope, d - 1, allow_star=False, max_items=2)
        return f"{{{text}}}", T(fields, many=False)

    def pred(self, scope: Scope, d: int) -> str:
        """A filter predicate, usually reading a field of the element: one
        that reads no data keeps all or nothing."""
        row = scope.frames[-1] if scope.frames else {}
        scalars = [(n, k) for n, k in row.items() if k in ("int", "text")]
        if not scalars or self.r.random() < 0.15:
            return self.scalar("bool", scope, d)
        name, k = self.r.choice(scalars)
        op = self.r.choice(["=", "!=", "<", ">", ">="] if k == "int" else ["=", "!="])
        other = self.scalar(k, scope, d - 1) if self.r.random() < 0.6 else self.r.choice(LITS[k])
        text = f"{name} {op} {other}"
        if self.r.random() < 0.2:
            text = f"({text} {self.r.choice(['and', 'or'])} {self.pred(scope, d - 1)})"
        return text

    # --- scalars ---

    def scalar(self, kind: str, scope: Scope, d: int) -> str:
        r = self.r.random()
        if d <= 0 or r < 0.3:
            found = self.pick_name(scope, lambda k: k == kind)
            if found is not None and self.r.random() < 0.75:
                return found[0]
            return self.r.choice(LITS[kind])
        r = self.r.random()
        if kind in ("int", "float"):
            if r < 0.4:
                op = self.r.choice(["+", "-", "*", "+", "*", "/", "%"])
                return f"{self.scalar(kind, scope, d - 1)} {op} {self.scalar('int', scope, d - 1)}"
            if r < 0.8:
                table, t = self.table(scope, d - 1)
                ints = [n for n, k in t.fields.items() if k == "int"]
                if kind == "float":
                    return f"avg({table}.{ints[0]})" if ints else "1.5"
                if not ints or self.r.random() < 0.4:
                    return f"count({table})"
                agg = self.r.choice(["sum", "sum", "min", "max"])
                return f"{agg}({table}.{self.r.choice(ints)})"
            if r < 0.9:
                return f"-{self.scalar(kind, scope, d - 1)}"
            singleton = self.r.choice(["term.weeks", "grading.pass_mark"])
            return singleton if kind == "int" else "0.5"
        if kind == "bool":
            if r < 0.45:
                k = self.r.choice(["int", "int", "text"])
                op = self.r.choice(["=", "!=", "<", ">", ">="] if k == "int" else ["=", "!="])
                return f"{self.scalar(k, scope, d - 1)} {op} {self.scalar(k, scope, d - 1)}"
            if r < 0.65:
                op = self.r.choice(["and", "or"])
                return f"({self.scalar('bool', scope, d - 1)} {op} {self.scalar('bool', scope, d - 1)})"
            if r < 0.85:
                table, t = self.table(scope, d - 1)
                inner = self.scalar("bool", scope.push(dict(t.fields)), d - 1)
                return f"{self.r.choice(['any', 'all'])}({table}.({inner}))"
            return f"not ({self.scalar('bool', scope, d - 1)})"
        # text
        found = self.pick_name(scope, lambda k: k == "text")
        return found[0] if found else '"Ada"'

    def query(self, d: int) -> str:
        r = self.r.random()
        scope = Scope()
        if r < 0.6:
            return self.table(scope, d)[0]
        if r < 0.8:
            return self.scalar(self.r.choice(["int", "bool", "float"]), scope, d)
        text, _ = self.items(scope, d)
        return f"{{{text}}}"


def generate(n: int, seed: int = 0, depth: int = 4, min_nodes: int = 8) -> list[str]:
    from nql.optimizer.core import node_count
    from spike.harness import execute, plan

    gen = Gen(seed)
    parser = Parser()
    out: list[str] = []
    seen: set[str] = set()
    attempts = 0
    rejected: dict[str, int] = {}
    while len(out) < n:
        attempts += 1
        source = gen.query(depth)
        if source in seen:
            continue
        seen.add(source)
        try:
            node = parser.parse(source)
            Annotator(CATALOG).annotate(node)
        except (ParseError, AnnotationError) as e:
            key = type(e).__name__ + ": " + str(e).split("\n")[0][:50]
            rejected[key] = rejected.get(key, 0) + 1
            continue
        except RecursionError:
            continue
        root = plan(source)
        if node_count(root) < min_nodes:
            continue
        outcome = execute(root)
        if outcome[0] == "error" and gen.r.random() < 0.8:
            continue
        out.append(source)
    print(f"generated {n} queries in {attempts} attempts", file=sys.stderr)
    if "-v" in sys.argv:
        for k, v in sorted(rejected.items(), key=lambda kv: -kv[1])[:12]:
            print(f"  {v:5d} {k}", file=sys.stderr)
    return out


if __name__ == "__main__":
    for q in generate(int(sys.argv[1]) if len(sys.argv) > 1 else 20):
        print(q)
