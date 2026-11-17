#!/usr/bin/env python3
"""Build a book cover: a solid colour with the title only (cover.tex).

Usage:
    python3 utils/book/cover.py utils/book/books/<name>/book.yaml [options]

Options:
    --color C          background colour: HTML hex (1D4ED8 is the website's
                       blue) or cmyk:c,m,y,k; default cmyk:1,0.72,0,0.04, a
                       print blue close to the website's
    --spine MM         spine width in mm; by default computed from the page
                       count of the built book and --caliper
    --caliper MM       paper thickness per sheet (default 0.154, expresta's
                       80 g/m² book paper); a sheet is two pages
    --bleed MM         bleed on every outer edge (default 2.5)
    --trim WxH         trim size in mm (default 148x210, A5)
    --preview          also render the front cover as PNG

Writes <name>-cover-wrap.pdf (back + spine + front on one sheet) and
<name>-cover-front.pdf (front alone), both CMYK, to utils/book/out/<name>/.
The title comes from the `metadata` of book.yaml;
`cover-title` (optional) sets the front title's lines, separated by "|".
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parent


def metadata(book_yaml: Path) -> dict[str, str]:
    """Read flat `key: value` entries under `metadata:` (no YAML library)."""
    meta: dict[str, str] = {}
    inside = False
    for line in book_yaml.read_text().splitlines():
        if re.match(r"^\S", line):
            inside = line.startswith("metadata:")
            continue
        m = re.match(r"^\s+([\w-]+):\s*(.+?)\s*$", line)
        if inside and m:
            meta[m.group(1)] = m.group(2).strip("\"'")
    return meta


def tex_escape(s: str) -> str:
    return re.sub(r"([&%$#_{}])", r"\\\1", s)


def page_count(pdf: Path) -> int:
    out = subprocess.run(["pdfinfo", str(pdf)], text=True, capture_output=True).stdout
    m = re.search(r"Pages:\s+(\d+)", out)
    return int(m.group(1)) if m else 0


def compile_cover(defs: dict[str, str], part: str, dst: Path) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        body = "".join(f"\\def\\{k}{{{v}}}" for k, v in {**defs, "coverfront": "1" if part == "front" else "0"}.items())
        cmd = ["lualatex", "-interaction=nonstopmode", "-halt-on-error",
               "-jobname=cover", body + f"\\input{{{TOOL_DIR / 'cover.tex'}}}"]
        res = subprocess.run(cmd, cwd=TOOL_DIR, text=True, capture_output=True,
                             env={"PATH": "/usr/bin:/bin", "TEXMFOUTPUT": tmp,
                                  "openout_any": "a"})
        built = TOOL_DIR / "cover.pdf"
        if res.returncode != 0 or not built.exists():
            log = (TOOL_DIR / "cover.log").read_text(errors="replace")
            sys.exit("cover failed:\n" + "\n".join(log.splitlines()[-30:]))
        gs = ["gs", "-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=pdfwrite",
              "-dPDFSETTINGS=/prepress", "-dCompatibilityLevel=1.4",
              "-sColorConversionStrategy=CMYK",
              "-sProcessColorModel=DeviceCMYK", "-dEmbedAllFonts=true",
              f"-sOutputFile={dst}", str(built)]
        subprocess.run(gs, check=True)
        for ext in ("pdf", "log", "aux"):
            (TOOL_DIR / f"cover.{ext}").unlink(missing_ok=True)


DEFAULT_COLOR = "cmyk:1,0.72,0,0.04"


def cover_defs(book_yaml: Path, spine: float, bleed: float,
               color: str = DEFAULT_COLOR, trim: str = "148x210") -> dict[str, str]:
    """The macros cover.tex reads, from book.yaml and the given sizes."""
    meta = metadata(book_yaml)
    name = book_yaml.parent.name
    w, h = (float(x) for x in trim.lower().split("x"))
    return {
        # The front title: `cover-title` with " | " marking line breaks, or
        # the title; each word in an \\mbox, so it never hyphenates.
        "covertitle": "\\\\".join(
            " ".join(f"\\mbox{{{w}}}" for w in tex_escape(line).split())
            for line in meta.get("cover-title", meta.get("title", name)).split("|")),
        "spinetitle": tex_escape(meta.get("title", name)),
        "covercolor": color if color.startswith("cmyk:") else color.lstrip("#").upper(),
        "trimw": f"{w}mm", "trimh": f"{h}mm",
        "spine": f"{spine}mm", "bleed": f"{bleed}mm",
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("book")
    ap.add_argument("--color", default=DEFAULT_COLOR)
    ap.add_argument("--spine", type=float)
    ap.add_argument("--caliper", type=float, default=0.154)
    ap.add_argument("--bleed", type=float, default=2.5)
    ap.add_argument("--trim", default="148x210")
    ap.add_argument("--preview", action="store_true")
    args = ap.parse_args()

    book_yaml = Path(args.book).resolve()
    name = book_yaml.parent.name
    out_dir = TOOL_DIR / "out" / name
    out_dir.mkdir(parents=True, exist_ok=True)

    spine = args.spine
    if spine is None:
        book_pdf = out_dir / f"{name}-print.pdf"
        if not book_pdf.exists():
            book_pdf = out_dir / f"{name}.pdf"
        pages = page_count(book_pdf) if book_pdf.exists() else 0
        if not pages:
            sys.exit("no built book to take the page count from; build it or pass --spine")
        spine = round(pages / 2 * args.caliper, 1)
        print(f"spine: {spine} mm ({pages} pages x {args.caliper} mm per sheet / 2)")

    defs = cover_defs(book_yaml, spine=spine, bleed=args.bleed,
                      color=args.color, trim=args.trim)
    for part in ("wrap", "front"):
        dst = out_dir / f"{name}-cover-{part}.pdf"
        compile_cover(defs, part, dst)
        print(f"{part}: {dst}")
        if args.preview:
            subprocess.run(["pdftoppm", "-r", "60", "-png", "-singlefile", str(dst),
                            str(dst.with_suffix(""))], check=True)


if __name__ == "__main__":
    main()
