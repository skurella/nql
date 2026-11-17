#!/usr/bin/env python3
"""Build a print-ready PDF book from repo Markdown.

Usage:
    python3 utils/book/build.py utils/book/books/<name>/book.yaml [options]

Options:
    --out DIR        output directory (default: utils/book/out/<name>)
    --preview SPEC   render pages to PNG for visual checks: "all", "1-20",
                     or "3,7,15-18"
    --dpi N          preview resolution (default 70)
    --spreads        also render facing-page spreads (left|right) as PNG
    --tex-only       stop after writing the .tex file
    --with-cover     also write <name>-with-cover.pdf: the front cover
                     (at trim size, see cover.py), a blank inside cover,
                     then the book, for reading on screen
    --print          build the print variant: the trim size plus bleed
                     on every side (--bleed, default 2.5mm), converted to
                     CMYK with Ghostscript, as <name>-print.pdf

Requirements: pandoc (3.x), LuaLaTeX with the packages in template.tex,
poppler-utils (pdftoppm) for previews. No Python packages.

The book's book.yaml is a pandoc defaults file: `input-files` (paths
relative to the book directory), `metadata` and `variables`. Figures are
found relative to the book directory.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parent


def run(cmd: list[str], cwd: Path, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=cwd, env=env, text=True, capture_output=True)


def git_commit(cwd: Path) -> str:
    res = run(["git", "rev-parse", "--short", "HEAD"], cwd)
    return res.stdout.strip() if res.returncode == 0 else ""


def pandoc(book_yaml: Path, out_tex: Path, extra: list[str]) -> None:
    book_dir = book_yaml.parent
    cmd = [
        "pandoc",
        "--defaults", str(book_yaml),
        "--from", "markdown+raw_html-implicit_figures",
        "--to", "latex",
        "--standalone",
        "--template", str(TOOL_DIR / "template.tex"),
        "--lua-filter", str(TOOL_DIR / "filters" / "book.lua"),
        "--top-level-division", "part",
        "--highlight-style", str(TOOL_DIR / "styles" / "book.theme"),
        "--syntax-definition", str(TOOL_DIR / "syntax" / "nql.xml"),
        "--syntax-definition", str(TOOL_DIR / "syntax" / "plaintext.xml"),
        "--metadata", f"commit={git_commit(book_dir)}",
        "--output", str(out_tex),
        *extra,
    ]
    res = run(cmd, book_dir)
    if res.stderr:
        sys.stderr.write(res.stderr)
    if res.returncode != 0:
        sys.exit(f"pandoc failed ({res.returncode})")


def lualatex(out_tex: Path, book_dir: Path) -> Path:
    env = dict(os.environ)
    # Trailing separator keeps the default search path.
    env["TEXINPUTS"] = f"{book_dir}{os.pathsep}{TOOL_DIR}{os.pathsep}"
    cmd = ["lualatex", "-interaction=nonstopmode", "-halt-on-error", out_tex.name]
    for attempt in range(4):
        res = run(cmd, out_tex.parent, env)
        log = out_tex.with_suffix(".log").read_text(errors="replace")
        if res.returncode != 0:
            tail = "\n".join(log.splitlines()[-40:])
            sys.exit(f"lualatex failed on pass {attempt + 1}:\n{tail}")
        if not re.search(r"Rerun to get|Label\(s\) may have changed|rerunfilecheck", log):
            break
    return out_tex.with_suffix(".pdf")


def to_cmyk(src: Path, dst: Path) -> Path:
    """Convert to CMYK for offset/digital print, keeping fonts embedded."""
    cmd = ["gs", "-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=pdfwrite",
           "-dPDFSETTINGS=/prepress", "-dCompatibilityLevel=1.6",
           "-sColorConversionStrategy=CMYK", "-sProcessColorModel=DeviceCMYK",
           "-dEmbedAllFonts=true", "-dSubsetFonts=true",
           f"-sOutputFile={dst}", str(src)]
    res = run(cmd, src.parent)
    if res.returncode != 0:
        sys.exit(f"ghostscript failed: {res.stderr[-2000:]}")
    return dst


def with_cover(book_yaml: Path, pdf: Path, dst: Path) -> Path:
    """Prepend the front cover (no bleed) and a blank inside cover."""
    sys.path.insert(0, str(TOOL_DIR))
    import cover  # noqa: PLC0415

    front = pdf.parent / "front-cover-screen.pdf"
    cover.compile_cover(cover.cover_defs(book_yaml, spine=0, bleed=0), "front", front)
    info = run(["pdfinfo", str(pdf)], pdf.parent).stdout
    m = re.search(r"Page size:\s+([\d.]+) x ([\d.]+)", info)
    w, h = (m.group(1), m.group(2)) if m else ("419.53", "595.28")
    blank = pdf.parent / "blank.pdf"
    run(["gs", "-q", "-o", str(blank), "-sDEVICE=pdfwrite",
         f"-dDEVICEWIDTHPOINTS={w}", f"-dDEVICEHEIGHTPOINTS={h}",
         "-dFIXEDMEDIA", "-c", "showpage"], pdf.parent)
    res = run(["pdfunite", str(front), str(blank), str(pdf), str(dst)], pdf.parent)
    if res.returncode != 0:
        sys.exit(f"pdfunite failed: {res.stderr}")
    front.unlink()
    blank.unlink()
    return dst


def report(log_path: Path) -> None:
    log = log_path.read_text(errors="replace")
    overfull = re.findall(r"Overfull \\hbox \(([\d.]+)pt too wide\) (.*?lines? [\d-]+)", log)
    big = [(float(w), where) for w, where in overfull if float(w) > 1.0]
    missing = sorted(set(re.findall(r"Missing character: There is no (\S+)", log)))
    undefined = sorted(set(re.findall(r"Reference `([^']+)' on page", log)))
    pages = re.search(r"Output written on .*?\((\d+) pages", log)
    print(f"pages: {pages.group(1) if pages else '?'}")
    print(f"overfull boxes > 1pt: {len(big)}")
    for w, where in sorted(big, reverse=True)[:25]:
        print(f"  {w:6.1f}pt  {where}")
    if missing:
        print(f"missing glyphs: {' '.join(missing)}")
    if undefined:
        print(f"undefined references: {', '.join(undefined)}")


def parse_pages(spec: str, count: int) -> list[int]:
    if spec == "all":
        return list(range(1, count + 1))
    pages: list[int] = []
    for part in spec.split(","):
        if "-" in part:
            a, b = part.split("-")
            pages.extend(range(int(a), int(b) + 1))
        else:
            pages.append(int(part))
    return [p for p in pages if 1 <= p <= count]


def page_count(pdf: Path) -> int:
    res = run(["pdfinfo", str(pdf)], pdf.parent)
    m = re.search(r"Pages:\s+(\d+)", res.stdout)
    return int(m.group(1)) if m else 0


def preview(pdf: Path, spec: str, dpi: int, spreads: bool) -> None:
    out = pdf.parent / "pages"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    pages = parse_pages(spec, page_count(pdf))
    for p in pages:
        run(["pdftoppm", "-r", str(dpi), "-png", "-f", str(p), "-l", str(p),
             "-singlefile", str(pdf), str(out / f"p{p:03d}")], pdf.parent)
    if spreads:
        # Facing pages: even page on the left, odd page on the right.
        try:
            from PIL import Image  # type: ignore
        except ImportError:
            print("spreads need Pillow; skipped")
            return
        for p in pages:
            if p % 2 == 0:
                left, right = out / f"p{p:03d}.png", out / f"p{p + 1:03d}.png"
                if left.exists() and right.exists():
                    a, b = Image.open(left), Image.open(right)
                    s = Image.new("RGB", (a.width + b.width + 8, max(a.height, b.height)), "#888")
                    s.paste(a, (0, 0))
                    s.paste(b, (a.width + 8, 0))
                    s.save(out / f"spread{p:03d}-{p + 1:03d}.png")
    print(f"previews: {out}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("book")
    ap.add_argument("--out")
    ap.add_argument("--preview")
    ap.add_argument("--dpi", type=int, default=70)
    ap.add_argument("--spreads", action="store_true")
    ap.add_argument("--tex-only", action="store_true")
    ap.add_argument("--print", action="store_true", dest="for_print")
    ap.add_argument("--with-cover", action="store_true")
    ap.add_argument("--bleed", default="2.5mm")
    args = ap.parse_args()

    book_yaml = Path(args.book).resolve()
    name = book_yaml.parent.name
    out_dir = Path(args.out).resolve() if args.out else TOOL_DIR / "out" / name
    out_dir.mkdir(parents=True, exist_ok=True)
    out_tex = out_dir / (f"{name}-print-rgb.tex" if args.for_print else f"{name}.tex")
    extra = ["--variable", f"bleed={args.bleed}"] if args.for_print else []

    pandoc(book_yaml, out_tex, extra)
    if args.tex_only:
        print(out_tex)
        return
    pdf = lualatex(out_tex, book_yaml.parent)
    report(out_tex.with_suffix(".log"))
    if args.for_print:
        pdf = to_cmyk(pdf, out_dir / f"{name}-print.pdf")
    print(f"pdf: {pdf}")
    if args.with_cover and not args.for_print:
        print(f"with cover: {with_cover(book_yaml, pdf, out_dir / f'{name}-with-cover.pdf')}")
    if args.preview:
        preview(pdf, args.preview, args.dpi, args.spreads)


if __name__ == "__main__":
    main()
