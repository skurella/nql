# The guide

The site's Docs and Tutorials pages, and the only source of their text. The site
renders these files (`web/scripts/stage-guide.mjs`); `cargo test -p nq --test guide`
runs their examples.

A page starts with frontmatter: `title`, `summary` and `order`; a `section` groups the
docs' sidebar. The docs are `docs/*.md` and the tutorials `tutorials/*.md`, each file's name
the page's address. Pages link to each other by relative `.md` paths, with GitHub's heading
anchors; a link to another file of the repository goes to GitHub. The site shows no HTML or
images.

- A ```` ```console ```` block holds commands after `$ ` and their output. A command goes on to
  the next line while a quote is open or after a last `\`. The test runs each page's commands in
  order, in a fresh copy of `rust/examples/` with the built `nq` first in `PATH` and nothing on
  standard input, and compares what each prints, errors included, exactly. `...` on a line of its
  own stands for any lines, where output is long or changes. The copy's own path is shown as
  `/examples`. A block marked `console no-run` is shown only.
- The copy holds `shop.db`, made from `shop.sql`, and the git repository `project`, made by
  `make-project.sh`, with the same commits every time. Its `nq.yaml` names them.
- A page with `needs: postgres` in its frontmatter runs only where `NQL_TEST_POSTGRES` names a
  server, as `postgres://nql@localhost:54329/postgres`; `$SHOP_URL` is then a new database
  loaded with `shop.sql`.
- `UPDATE_GUIDE=1` writes what the commands print into the pages. `GUIDE_PAGE=nq.md` runs one.
- A ```` ```rust ```` block is compiled and run as a doc test of the crate its page names in
  `rust-crate`. That crate's `src/lib.rs` includes the page, and the test checks that it does:

  ```rust ignore
  #[cfg(doctest)]
  #[doc = include_str!("../../../guide/docs/rust.md")]
  pub struct RustGuide;
  ```

  `cargo test -p nql-rust --doc` then runs them. ```` ```rust ignore ```` is shown only.
- A ```` ```nql ```` block is parsed. A ```` ```yaml ```` block is read as an `nq.yaml` when its
  first line is `# nq.yaml`. Every block names its language.
