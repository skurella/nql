#!/usr/bin/env python3
"""Tile rendered page PNGs into contact sheets of facing-page spreads.

Usage: python3 utils/book/contact_sheet.py PAGES_DIR [--per-sheet 12]

Pages are laid out as a book opens: page 1 alone on the right, then
even|odd spreads. Needs Pillow.
"""
import argparse
import glob
import re
from pathlib import Path

from PIL import Image, ImageDraw

ap = argparse.ArgumentParser()
ap.add_argument("pages")
ap.add_argument("--per-sheet", type=int, default=12, help="spreads per sheet")
args = ap.parse_args()
d = Path(args.pages)
files = {int(re.search(r"p(\d+)", f).group(1)): f for f in glob.glob(str(d / "p[0-9]*.png"))}
if not files:
    raise SystemExit("no pages")
w, h = Image.open(next(iter(files.values()))).size
last = max(files)
spreads = [(None, 1)] + [(p, p + 1) for p in range(2, last + 1, 2)]
cols = 3
for k in range(0, len(spreads), args.per_sheet):
    chunk = spreads[k:k + args.per_sheet]
    rows = (len(chunk) + cols - 1) // cols
    sheet = Image.new("RGB", (cols * (2 * w + 30), rows * (h + 30)), "#6b6b6b")
    draw = ImageDraw.Draw(sheet)
    for i, (l, r) in enumerate(chunk):
        x, y = (i % cols) * (2 * w + 30) + 10, (i // cols) * (h + 30) + 20
        for j, p in enumerate((l, r)):
            if p in files:
                sheet.paste(Image.open(files[p]), (x + j * w, y))
                draw.text((x + j * w + 4, y - 14), f"p{p}", fill="white")
    out = d / f"sheet{k // args.per_sheet:02d}.png"
    sheet.save(out)
    print(out)
