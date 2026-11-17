#!/usr/bin/env python3
"""Build an EPUB from the same sources as the printed book.

Usage:
    python3 utils/book/epub.py utils/book/books/<name>/book.yaml [--check]

Converts the book's TikZ figures to SVG, renders the front cover (see
cover.py) as the cover image, embeds the book's fonts, and runs pandoc
with filters/epub.lua and styles/epub.css. Writes
utils/book/out/<name>/<name>.epub. `--check` validates it with epubcheck.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOL_DIR))

import cover  # noqa: E402

FONTS = [
    "/usr/share/texlive/texmf-dist/fonts/opentype/adobe/sourceserifpro/SourceSerifPro-Regular.otf",
    "/usr/share/texlive/texmf-dist/fonts/opentype/adobe/sourceserifpro/SourceSerifPro-RegularIt.otf",
    "/usr/share/texlive/texmf-dist/fonts/opentype/adobe/sourceserifpro/SourceSerifPro-Bold.otf",
    "/usr/share/texlive/texmf-dist/fonts/opentype/adobe/sourcesanspro/SourceSansPro-Regular.otf",
    "/usr/share/texlive/texmf-dist/fonts/opentype/adobe/sourcesanspro/SourceSansPro-Bold.otf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Bold.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Italic.ttf",
]

FIGURE_DOC = r"""\documentclass[border=1mm]{standalone}
\usepackage{fontspec}
\setmainfont{Source Serif Pro}
\setsansfont{Source Sans Pro}
\setmonofont{JetBrains Mono}[Scale=MatchLowercase]
\input{figure-preamble.tex}
\begin{document}
\input{%s}
\end{document}
"""


def run(cmd: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    res = subprocess.run(cmd, cwd=cwd, env=env, text=True, capture_output=True)
    if res.returncode != 0:
        sys.exit(f"failed: {' '.join(cmd[:3])}\n{res.stdout[-1500:]}\n{res.stderr[-1500:]}")


def figure_svgs(fig_dir: Path, out_dir: Path) -> None:
    """Each TikZ figure, compiled on its own, as SVG with text as outlines."""
    out_dir.mkdir(parents=True, exist_ok=True)
    for fig in sorted(fig_dir.glob("*.tikz")):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "fig.tex").write_text(FIGURE_DOC % fig.as_posix())
            env = {"TEXINPUTS": f"{TOOL_DIR}:{fig.parent}:", "PATH": "/usr/bin:/bin"}
            run(["lualatex", "-interaction=nonstopmode", "-halt-on-error", "fig.tex"], Path(tmp), env)
            run(["pdftocairo", "-svg", "fig.pdf", str(out_dir / f"{fig.stem}.svg")], Path(tmp))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("book")
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()

    book_yaml = Path(args.book).resolve()
    book_dir = book_yaml.parent
    name = book_dir.name
    out_dir = TOOL_DIR / "out" / name
    work = out_dir / "epub"
    work.mkdir(parents=True, exist_ok=True)

    figure_svgs(book_dir / "figures", work / "figures")

    front_pdf = work / "cover.pdf"
    cover.compile_cover(cover.cover_defs(book_yaml, spine=0, bleed=0), "front", front_pdf)
    run(["pdftoppm", "-png", "-singlefile", "-scale-to-y", "2400", "-scale-to-x", "-1",
         str(front_pdf), str(work / "cover")], work)

    # EPUB needs an ISO date; the book's `date` is free text for the title page.
    iso = subprocess.run(["git", "log", "-1", "--format=%cs"], cwd=book_dir,
                         text=True, capture_output=True).stdout.strip()
    meta_xml = work / "metadata.xml"
    meta_xml.write_text(f"<dc:date>{iso}</dc:date>\n")

    epub = out_dir / f"{name}.epub"
    cmd = [
        "pandoc",
        "--defaults", str(book_yaml),
        "--from", "markdown+raw_html-implicit_figures",
        "--to", "epub3",
        "--lua-filter", str(TOOL_DIR / "filters" / "epub.lua"),
        "--metadata", f"figure-dir={work / 'figures'}",
        "--css", str(TOOL_DIR / "styles" / "epub.css"),
        "--epub-cover-image", str(work / "cover.png"),
        "--epub-metadata", str(meta_xml),
        "--split-level", "2",
        "--toc", "--toc-depth", "2",
        "--highlight-style", str(TOOL_DIR / "styles" / "book.theme"),
        "--syntax-definition", str(TOOL_DIR / "syntax" / "nql.xml"),
        "--syntax-definition", str(TOOL_DIR / "syntax" / "plaintext.xml"),
        *[f"--epub-embed-font={f}" for f in FONTS],
        "--output", str(epub),
    ]
    res = subprocess.run(cmd, cwd=book_dir, text=True, capture_output=True)
    if res.stderr:
        sys.stderr.write(res.stderr)
    if res.returncode != 0:
        sys.exit("pandoc failed")
    print(f"epub: {epub}")
    if args.check:
        res = subprocess.run(["java", "-jar", "/usr/share/java/epubcheck.jar", str(epub)], text=True, capture_output=True)
        print("\n".join(res.stdout.splitlines()[-6:]) or res.stderr[-2000:])


if __name__ == "__main__":
    main()
