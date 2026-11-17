# Book tooling

Turns a repo Markdown document into a print-ready PDF book:

- A5 (or any KOMA paper size)
- title page, imprint and table of contents
- part divider pages, with chapters starting on right-hand pages
- running heads, and page numbers in the outer corners
- numbered and captioned listings, tables and figures
- syntax-colored code, with NQL included
- TikZ figures

The Markdown stays readable on GitHub. Everything specific to print is in
HTML comments, which GitHub does not show.

## Requirements

- pandoc 3.x
- LuaLaTeX with KOMA-Script, tcolorbox, fvextra, TikZ and microtype
- the fonts: Source Serif Pro, Source Sans Pro, JetBrains Mono, and STIX Two Math and DejaVu Sans as fallbacks for symbols
- poppler-utils for previews
- Pillow (optional) for facing-page spreads

On Ubuntu 24.04:

```sh
apt-get install -y --no-install-recommends texlive-luatex texlive-latex-extra \
  texlive-latex-recommended texlive-pictures texlive-fonts-extra \
  fonts-jetbrains-mono ghostscript lmodern poppler-utils pandoc
```

## Usage

```sh
python3 utils/book/build.py utils/book/books/stream-processing/book.yaml
python3 utils/book/build.py utils/book/books/stream-processing/book.yaml --preview 1-20 --spreads
python3 utils/book/preview_figure.py utils/book/books/stream-processing/figures/tumbling.tikz
```

The PDF and the previews go to `utils/book/out/<book>/`, which git ignores. The build prints:

- the page count
- overfull lines
- characters with no glyph in any font
- undefined references
- `[book]` warnings, such as a code block or table without a caption, or a written chapter number that disagrees with the computed one

## Layout

| Path | What it is |
| --- | --- |
| `build.py` | Runs pandoc, then LuaLaTeX until references settle, then reports and previews. |
| `template.tex` | The page design: paper, fonts, colors, headings, running heads, code boxes, callouts, title and imprint pages. |
| `figure-preamble.tex` | Colors and TikZ styles, shared by the template and figure previews. |
| `filters/book.lua` | Maps the document's structure to the book's and applies directives. Its header comment is the reference for the source conventions. |
| `syntax/*.xml` | Syntax definitions for pandoc (KDE format): NQL, and `plaintext` for uncolored listings. |
| `styles/book.theme` | Colors for syntax highlighting. |
| `cover.py`, `cover.tex` | The cover (see below). |
| `preview_figure.py` | Renders one TikZ figure on its own, with the book's fonts, and checks its width. |
| `books/<name>/book.yaml` | One book: its sources (pandoc `input-files`), metadata and variables. |
| `books/<name>/figures/*.tikz` | That book's figures: bare `tikzpicture`s using the styles `book` and `booksmall`. |

## Source conventions

These are described in full in `filters/book.lua`.

- `# Part I — Title` starts a part. The first `#` heading is the title and is dropped.
- `## 12. Chapter` and `### 12.3 Section` are numbered by LaTeX. Written numbers are checked against LaTeX's numbering and removed.
- `## …` headings before the first part form the front matter, unnumbered.
- Paragraphs between the title and the first `##` go on the imprint page.
- A paragraph that is only bold text becomes a minor heading. A bold lead-in at the start of a paragraph is set in the heading font.
- `> **NQL note.** …` becomes a note box. Any other quote with a bold lead-in becomes a definition box.
- `Chapter 11.4` in running text becomes a link.
- Directives are HTML comments that apply to the next block:
  - `<!-- book: caption="…" label="lst:…" -->`
  - `<!-- book: caption="…" label="tbl:…" widths="0.3 0.7" -->`
  - `<!-- book: figure="figures/x.tikz" caption="…" label="fig:x" -->`, which replaces an ASCII diagram. Add `insert` to place a new figure instead.
  - `<!-- book: backmatter -->`, `<!-- book: clearpage -->`, `<!-- book: skip -->`

## Adding a book

1. Create `books/<name>/book.yaml`, copying the existing one.
2. Add the directives to the source Markdown.
3. Build, preview, and iterate. Keep code lines at 66 characters or fewer: longer lines wrap with a ↪ marker.

## Printing

`--print` builds `<name>-print.pdf` for the press, next to the screen PDF:

- The page is the trim size plus bleed on every side. The default bleed is 2.5 mm, which is what expresta.eu asks for: an A5 page becomes 153 × 215 mm. Change it with `--bleed 3mm`. The design stays at trim size, centred, and nothing runs into the bleed.
- Colors are CMYK. Every color is defined in CMYK, so gray and black text uses black ink only, and Ghostscript converts the result to DeviceCMYK with fonts embedded.
- There are no trim marks, since that shop does not want them.

```sh
python3 utils/book/build.py utils/book/books/stream-processing/book.yaml --print
```

## EPUB

`epub.py` builds `<name>.epub` from the same sources, for phones and e-readers, where the text reflows to the screen:

```sh
python3 utils/book/epub.py utils/book/books/stream-processing/book.yaml --check
```

- It honours the same directives as the PDF, through `filters/epub.lua`: captions numbered per chapter, figures converted from TikZ to SVG, note and definition boxes.
- The front cover becomes the cover image.
- The fonts are embedded, and `styles/epub.css` sets the look. Long code lines wrap rather than being cut off.
- `--check` validates the result with epubcheck (`apt-get install epubcheck`).

The EPUB is checked in next to the screen PDF.

## Cover

`cover.py` builds the cover as a separate file: a solid colour with the title only, set in the website's font (Geist, in `fonts/`).

```sh
python3 utils/book/cover.py utils/book/books/stream-processing/book.yaml --preview
```

It writes two CMYK files with 2.5 mm bleed: `<name>-cover-wrap.pdf`, the back, spine and front on one sheet, and `<name>-cover-front.pdf`, the front alone.

- The spine width is computed from the page count of the built book and the paper's thickness per sheet (`--caliper`, default 0.154 mm). Use `--spine` for the shop's exact figure.
- The title is set on the spine only if the spine is wider than 6 mm.

The files sent to the printer are checked in under `books/<name>/print/`: the interior (`--print`), and both cover files.

The version for reading on screen is checked in as `books/<name>/<name>.pdf`. It is built with `--with-cover`: the front cover at trim size, a blank inside cover, then the book.
- `--color` takes HTML hex or `cmyk:c,m,y,k`.
- `cover-title` in `book.yaml` sets the front title's line breaks.
