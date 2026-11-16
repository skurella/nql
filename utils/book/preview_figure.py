#!/usr/bin/env python3
"""Render TikZ figures standalone, as they will look in the book.

Usage:
    python3 utils/book/preview_figure.py FIGURE.tikz [FIGURE.tikz ...] [--dpi 200]

Each figure is compiled with the book's fonts, colors and TikZ styles
(figure-preamble.tex) and written as PNG next to the build output in
utils/book/out/figures/. The printed width is checked against the book's
text width (114 mm on A5 with the default margins).
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parent
TEXT_WIDTH_MM = 114.0

DOC = r"""\documentclass[border=2mm]{standalone}
\usepackage{fontspec}
\setmainfont{Source Serif Pro}
\setsansfont{Source Sans Pro}
\setmonofont{JetBrains Mono}[Scale=MatchLowercase]
\input{figure-preamble.tex}
\begin{document}
\input{%s}
\end{document}
"""


def render(fig: Path, out_dir: Path, dpi: int) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        tex = Path(tmp) / "fig.tex"
        tex.write_text(DOC % fig.as_posix())
        env = {"TEXINPUTS": f"{TOOL_DIR}:{fig.parent}:", "PATH": "/usr/bin:/bin"}
        res = subprocess.run(["lualatex", "-interaction=nonstopmode", "-halt-on-error", "fig.tex"],
                             cwd=tmp, env=env, text=True, capture_output=True)
        if res.returncode != 0:
            log = (Path(tmp) / "fig.log").read_text(errors="replace")
            err = [l for l in log.splitlines() if l.startswith("!")]
            print(f"FAIL {fig.name}: {' | '.join(err[:3]) or 'see log'}")
            print("\n".join(log.splitlines()[-25:]))
            return
        info = subprocess.run(["pdfinfo", "fig.pdf"], cwd=tmp, text=True, capture_output=True).stdout
        m = re.search(r"Page size:\s+([\d.]+) x ([\d.]+) pts", info)
        w_mm = float(m.group(1)) * 25.4 / 72 - 4 if m else 0  # minus the 2mm border
        h_mm = float(m.group(2)) * 25.4 / 72 - 4 if m else 0
        png = out_dir / fig.stem
        subprocess.run(["pdftoppm", "-r", str(dpi), "-png", "-singlefile", "fig.pdf", str(png)], cwd=tmp)
        flag = "  TOO WIDE" if w_mm > TEXT_WIDTH_MM else ""
        print(f"ok   {fig.name}: {w_mm:.0f} x {h_mm:.0f} mm -> {png}.png{flag}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("figures", nargs="+")
    ap.add_argument("--dpi", type=int, default=200)
    args = ap.parse_args()
    out_dir = TOOL_DIR / "out" / "figures"
    out_dir.mkdir(parents=True, exist_ok=True)
    for f in args.figures:
        render(Path(f).resolve(), out_dir, args.dpi)
    sys.exit(0)


if __name__ == "__main__":
    main()
