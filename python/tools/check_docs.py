"""Check the docs collection (`docs/`, an mdbase collection) and the doc
paths the rest of the repo cites.

- Each page's frontmatter fits the JSON Schema of its type (`docs/_types/`),
  the page is in its type's folder, and its first heading is its title.
- Every relative link in a page leads to an existing file, and a link to a
  heading of a page to one of its headings.
- Exactly the `partial` language pages have a "Not implemented yet" section.
- Every page but a direction is linked from a page other than
  `docs/README.md`, which lists every page once, with its title, summary,
  and status or date.
- Every `docs/….md` path cited outside `docs/` exists, and every Markdown
  file an `AGENTS.md` names is the name of a file somewhere in the repo.

Usage, from `python/`: `uv run python tools/check_docs.py`
"""

import re
import subprocess
import sys
from pathlib import Path
from typing import Any, cast

import jsonschema
import yaml

REPO = Path(__file__).resolve().parents[2]
DOCS = REPO / "docs"
README = DOCS / "README.md"

# `[text](destination)` or `[text](destination "title")`; the text may wrap.
LINK = re.compile(r"(?<!!)\[(?:[^\[\]]|\[[^\[\]]*\])*\]\(\s*([^)\s]+)(?:\s+\"[^\"]*\")?\s*\)")
URL = re.compile(r"[a-zA-Z][a-zA-Z0-9+.-]*:")
HEADING = re.compile(r"#{1,6} (.*)")
README_ROW = re.compile(r"\| (?:(\S+) \| )?\[(.*?)\]\(([^)]+)\) \| (.*?) \|(?: (\w+) \|)?")
GUIDE_FILES = ("rust/guide/", "web/tests/fixtures/guide/", "web/tests/stage-guide.test.mjs")
CITED_PATH = re.compile(r"(?<![\w-]/)(?<![\w-])docs/[\w./-]+\.md")
# A Markdown file named in backticks by a rules file, perhaps without its folder.
NAMED_PAGE = re.compile(r"`([\w./-]*\w\.md)`")
CITING_SUFFIXES = {".py", ".lark", ".md", ".ts", ".tsx", ".mjs", ".yml", ".json", ".rs", ".toml"}


class Loader(yaml.SafeLoader):
    """YAML without timestamps, so that a page's `date` stays a string."""


Loader.yaml_implicit_resolvers = {
    key: [(tag, regexp) for tag, regexp in resolvers if tag != "tag:yaml.org,2002:timestamp"]
    for key, resolvers in yaml.SafeLoader.yaml_implicit_resolvers.items()
}


def split(path: Path) -> tuple[dict[str, Any], str]:
    """A page's frontmatter and body."""
    text = path.read_text()
    if not text.startswith("---\n"):
        return {}, text
    end = text.find("\n---\n", 4)
    if end < 0:
        return {}, text
    front = cast(dict[str, Any] | None, yaml.load(text[4:end], Loader=Loader))
    return front or {}, text[end + 5 :]


def without_code(body: str) -> str:
    body = re.sub(r"```.*?```", "", body, flags=re.S)
    return re.sub(r"`[^`\n]*`", "", body)


def anchors(body: str) -> set[str]:
    """GitHub's anchors for the headings of a page."""
    found: set[str] = set()
    for line in re.sub(r"```.*?```", "", body, flags=re.S).splitlines():
        if (heading := HEADING.match(line)) is None:
            continue
        # The text of a link, without its destination; no closing `#`s.
        text = re.sub(r"\]\([^)]*\)", "", heading.group(1)).rstrip("# ")
        text = text.strip().lower().replace("`", "")
        base = re.sub(r"[^\w\- ]", "", text).replace(" ", "-")
        name, n = base, 1
        while name in found:
            name, n = f"{base}-{n}", n + 1
        found.add(name)
    return found


def check() -> list[str]:
    problems: list[str] = []

    # The types, by name, and the pages.
    types: dict[str, dict[str, Any]] = {}
    type_pages = {path: split(path) for path in sorted((DOCS / "_types").glob("*.md"))}
    for front, _ in type_pages.values():
        jsonschema.Draft202012Validator.check_schema(front["schema"]["value"])
        types[front["name"]] = front
    page_paths = set(DOCS.rglob("*.md")) - set(type_pages) - {README}
    pages = {path: split(path) for path in sorted(page_paths)}
    readme_body = README.read_text()
    bodies = {path: body for path, (_, body) in {**pages, **type_pages}.items()}
    bodies[README] = readme_body

    def check_link(source: Path, dest: str) -> Path | None:
        """The page a link leads to, if it leads to one."""
        if URL.match(dest):
            return None
        target, _, anchor = dest.partition("#")
        target_path = (source.parent / target).resolve() if target else source
        where = source.relative_to(DOCS)
        if target_path not in bodies:
            # A file that is not a page, such as source code, has no headings to check.
            if not target_path.exists():
                problems.append(f"{where}: link to {dest}: no such file")
            return None
        if not anchor:
            return target_path
        if anchor not in anchors(bodies[target_path]):
            problems.append(f"{where}: link to {dest}: no such heading")
        return target_path

    # Frontmatter, title and the "Not implemented yet" section of each page.
    for path, (front, body) in pages.items():
        where = path.relative_to(DOCS)
        declared = front.get("type")
        if declared not in types:
            problems.append(f"{where}: type {declared!r} is not one of {sorted(types)}")
            continue
        kind = types[declared]
        try:
            jsonschema.validate(
                front,
                kind["schema"]["value"],
                cls=jsonschema.Draft202012Validator,
                format_checker=jsonschema.FormatChecker(),
            )
        except jsonschema.ValidationError as error:
            problems.append(f"{where}: {error.message}")
        folder = kind["match"]["path_glob"].split("/")[0]
        if where.parts[0] != folder:
            problems.append(f"{where}: a {declared} page outside {folder}/")
        for field in kind.get("collection", {}).get("links", {}):
            for dest in front.get(field, []):
                check_link(path, dest)
        first_heading = next(
            (line[2:] for line in body.splitlines() if line.startswith("# ")), None
        )
        if first_heading != front.get("title"):
            problems.append(f"{where}: first heading {first_heading!r} is not the title")
        if declared == "language":
            is_partial = front.get("status") == "partial"
            has_section = "\n## Not implemented yet\n" in body
            if is_partial != has_section:
                problems.append(
                    f"{where}: status {front.get('status')!r}, "
                    f'"Not implemented yet" section present: {has_section}'
                )

    # Links in the text of every page, and which pages are linked from another.
    linked: set[Path | None] = set()
    for path, body in bodies.items():
        targets = {check_link(path, link.group(1)) for link in LINK.finditer(without_code(body))}
        # The README links to every page, so its links do not count; nor does
        # a page's link to itself.
        if path != README:
            linked.update(targets - {None, path})
    # Directions are listed only in the README: no other page links to one.
    directions = {path for path in pages if path.parent == DOCS / "directions"}
    problems.extend(
        f"{path.relative_to(DOCS)}: no page other than README.md links here"
        for path in pages
        if path not in linked | directions
    )

    # The README lists every page once, as its frontmatter describes it.
    rows: dict[Path, list[tuple[str, str, str | None, str | None]]] = {}
    for date, title, dest, summary, status in README_ROW.findall(readme_body):
        # A `|` inside a table cell is written with a backslash before it.
        row = (title, summary.replace("\\|", "|"), status or None, date or None)
        rows.setdefault((DOCS / dest).resolve(), []).append(row)
    for path, (front, _) in pages.items():
        where = path.relative_to(DOCS)
        expected = (
            front.get("title"),
            front.get("summary"),
            front.get("status"),
            front.get("date"),
        )
        if rows.get(path) != [expected]:
            problems.append(f"{where}: README.md has {rows.get(path, [])}, expected {expected}")

    # Doc paths cited by the rest of the repo.
    tracked = subprocess.run(
        ["git", "ls-files", "-z"], cwd=REPO, capture_output=True, text=True, check=True
    ).stdout.split("\0")
    for name in tracked:
        path = REPO / name
        if path.suffix not in CITING_SUFFIXES:
            continue
        # The guide has a `docs/` of its own, whose links the site's build checks.
        if name.startswith(GUIDE_FILES):
            continue
        if name.startswith("docs/"):
            continue
        # A tracked file may be deleted in the working tree.
        if not path.is_file():
            continue
        text = path.read_text()
        for cited in sorted(set(CITED_PATH.findall(text))):
            if not (REPO / cited).is_file():
                problems.append(f"{name}: cites {cited}, which does not exist")
        if path.name != "AGENTS.md":
            continue
        # A name with its `docs/` path was checked above.
        for named in sorted(set(NAMED_PAGE.findall(text)) - set(CITED_PATH.findall(text))):
            if not any(("/" + other).endswith("/" + named) for other in tracked):
                problems.append(f"{name}: names {named}, which no file is called")

    print(f"{len(pages)} pages, {len(types)} types")
    return problems


if __name__ == "__main__":
    found = check()
    for problem in found:
        print("PROBLEM", problem)
    sys.exit(1 if found else 0)
