# The guide

The site's Docs and Tutorials pages, and the only source of their text. The site
renders these files (`web/scripts/stage-guide.mjs`); `cargo test -p nq --test guide`
runs their examples.

A page starts with frontmatter: `title`, `summary` and `order`; a `section` groups the
docs' sidebar. The docs are `docs/*.md` and the tutorials `tutorials/*.md`, each file's name
the page's address. Pages link to each other by relative `.md` paths, with GitHub's heading
anchors; a link to another file of the repository goes to GitHub. The site shows no HTML or
images.

- A ```` ```console ```` block holds commands after `$ ` and their output. The test runs
  each command in `rust/examples/` and compares the output exactly;
  `UPDATE_GUIDE=1` writes the actual output into the file. `...` on a line of its own stands
  for any lines, where output is long or changes. A block marked `console no-run` is shown only.
- A ```` ```rust ```` block is compiled and run as a doc test of the crate its page names in
  `rust-crate`. ```` ```rust ignore ```` is shown only.
- A ```` ```nql ```` block is parsed. A ```` ```yaml ```` block is read as an `nq.yaml` when its
  first line is `# nq.yaml`.
