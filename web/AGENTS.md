# AGENTS.md — web/

This file provides guidance to Claude Code and Codex when working in the `web/` directory (the Next.js landing page and playground, deployed to Cloudflare Workers via OpenNext).

## Dev commands

```sh
npm run dev          # Next.js dev server (fast iteration; reads .dev.vars)
npm run preview      # Cloudflare local preview via wrangler (reads .dev.vars; closest to prod)
npm run typecheck    # tsc --noEmit
npm test             # unit tests in tests/ (node:test); stages assets first
npm run test:update-snapshots  # rewrite the DOM and playground snapshots after an intended change
npm run deploy       # full build + wrangler deploy (requires CLOUDFLARE_API_TOKEN in env)
npm run test:smoke   # cf-build, then Playwright against wrangler dev (as CI does)
```

The smoke test (`smoke/`, `playwright.config.ts`) serves the built worker with a fresh
local D1 and test-only settings passed as `--var` flags; it needs no `.dev.vars`. First
time locally: `npx playwright install chromium`. Every smoke test fails on a failed request
or a 4xx/5xx response from the site's own origin, except aborted ones; to simulate a failing
API, use `route.abort("aborted")`, not a 4xx/5xx `route.fulfill`.

In a Claude Code cloud session, where that browser download is not available, run
`uv sync --extra dev` in `python/` (for the tests), then `npm ci` and `npm run cf-typegen` in
`web/`, then `npm run test:smoke -- --config <throwaway config>`. The throwaway config lives
in `web/`, uncommitted, since `playwright.config.ts` resolves its paths from there; it
spreads `playwright.config.ts`, and its `use`, and sets `use.launchOptions.executablePath`
to `/opt/pw-browsers/chromium`.

Smoke steps set editor text with the `replaceText` helper (select all, then type), never
`locator.fill`: an editor update between fill's selection and its insert makes CodeMirror
append the text instead of replacing it. To reproduce a flake, loop inside one throwaway test
with the CPU throttled through CDP (`Emulation.setCPUThrottlingRate`).

The playground runs the Rust implementation (`rust/`, crate `nql-wasm`) built to WebAssembly.
`npm run stage-assets` builds it (cargo from `rust/`, so `rust/.cargo/config.toml` applies),
runs `wasm-bindgen`, and stages the wasm and its JS glue in `public/nql/` under content-hashed
names, with `lib/.generated/nqlWasm.ts` holding their URLs and the sample catalog (from
`rust/corpus/corpus.json`). It then runs the language tour's queries and records their results
in `lib/.generated/tourResults.ts` (a failing tour query fails it). It needs a Rust toolchain
with the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the version `rust/Cargo.lock`
pins; it says so when one is missing. It runs automatically before `npm run dev` and `npm test`
(`predev`, `pretest`) and before `next build` (`prebuild`, so `preview` and `deploy` too). After
editing `lib/tourExamples.json` or a file under `rust/`, rerun it or restart `npm run dev`; the
browser does not see the change until then.
`pretest` also runs `scripts/stage-test-assets.mjs`, which stages the Python implementation
(`.generated/python`) for the tests that run it through Pyodide (`tests/support/pyodideBridge.mjs`,
a devDependency): the playground snapshot (Python's output, committed) is compared with what the
Rust compiler gives, and a few other tests run on both. The site's build and deploy need no Python.
CI stages the assets once, in its own step, and runs the npm scripts with `--ignore-scripts`:
a new `pre`/`post` script in `package.json` does not run in CI, so add its work to the
workflow too.

The playground snapshot test (`tests/playground-snapshots.test.mjs`) keeps Python's committed
snapshot with `t.assert.snapshot`, and compares the Rust compiler's output for each query with
Python's from the same run, after one rule (literals and scan keys in the text plan's lines are
written as NQL writes them). A
query that differs by design is in `tests/wasm-divergent-queries.json` with the kind of outcome
Rust gives it (a 64-bit departure, `rust/SPIKE.md`); the test fails when a listed query matches.

Snapshot tests are declared through `snapshots.test` / `snapshots.describe`
(`tests/snapshotEntries.mjs`), one snapshot per test; a final test fails on snapshot entries
no test produced.

Before running the playground locally, do the one-time setup in `web/README.md`, including
applying `schema.sql` to the local D1: without it feedback is not stored. Open `next dev` as `localhost`, not `127.0.0.1`: it
blocks `127.0.0.1` as a cross-origin dev origin, so the page never hydrates.

To look at open PRs from another device on the same network, such as a phone, run
`scripts/preview-prs.sh <pr>...` (macOS; `--status` lists the previews, `--stop` removes
them). It checks each PR out into its own worktree, serves it on port 3000 plus the PR number
and prints the URLs. A background loop keeps each preview on its PR's head and drops
it once the PR is merged or closed. Use it instead of starting `next dev` by hand, which would
skip the asset staging and the LAN-origin settings the script applies. The script header
explains the details.

## Environment / secrets

| File | Read by | Purpose |
|---|---|---|
| `.dev.vars` | `next dev` (through `initOpenNextCloudflareForDev`), `wrangler dev` / `preview` | Local secrets |
| Cloudflare dashboard secrets | deployed Worker | Production secrets |

**Never put `TURNSTILE_SECRET_KEY` in any `.env*` file.** Next.js/esbuild
inlines `.env.local` values at build time; they get baked into the deployed Cloudflare
Worker bundle and shadow the real Cloudflare secrets at runtime. `opennextjs-cloudflare
build` also copies `.env`, `.env.local` and `.env.{production,development,test}[.local]`
into `.open-next/cloudflare/next-env.mjs`, so even `.env.development.local` ships in the
bundle.

## Cloudflare types (`cloudflare-env.d.ts`)

This file is gitignored (it's generated from `wrangler.jsonc`). It must exist before
building or typechecking, or TypeScript will not see Cloudflare bindings like `DB`.

```sh
npm run cf-typegen   # regenerate cloudflare-env.d.ts; needs no API token
```

CI runs this before `next build`. If you see `Property 'DB' does not exist on type
'CloudflareBindings'`, regenerate this file.

## Deployment

```sh
# Set secrets on the worker before first deploy (one-time). The Turnstile site key
# is public and lives in wrangler.jsonc's `vars`.
wrangler secret put TURNSTILE_SECRET_KEY --name nql-playground

npm run deploy
```

`wrangler deploy` will prompt about custom domains (`nql.dev`, `www.nql.dev`) if they
point to another worker. Answer Y to cut over.

To check a deploy, `GET https://nql.dev/api/health` reports the deployed `git_sha`. A cloud
session needs `nql.dev` in its environment's allowed hosts.

### Branch previews

The "Preview" workflow (`.github/workflows/preview.yml`) builds a branch and uploads it as a
[Cloudflare Preview](https://developers.cloudflare.com/workers/previews/). It runs only on
request; when the owner asks to preview a branch, push it and run:

```sh
gh workflow run preview.yml --ref <branch>
```

The preview is at `https://<branch>.nql.dev`; the run's summary gives the exact address, since a
name with other characters than letters, digits and dashes is changed to fit. The preview keeps the commit it was built from until the workflow runs again. GitHub runs the
branch's own copy of the workflow, so bring a branch that lacks it up to date with `main` first.
A branch whose site is built from `rust/` needs `rust-port`'s copy, which also installs the Rust
tools: `git checkout origin/rust-port -- .github/workflows/preview.yml`.

A preview is public, sends `noindex`, and takes its vars and bindings from the `previews` block
of `wrangler.jsonc`, not the production ones. It has no database and no Turnstile secret: the
feedback form shows but stores nothing. Cloudflare keeps 100 previews and drops the least
recently updated one; `npx wrangler preview delete --name <branch>` deletes one sooner.

## Conventions

- **Follow the OS, don't duplicate it.** The site follows the visitor's
  OS preferences, such as colour scheme and reduced motion, and adds
  no toggles of its own for them.
- **Colours come from the tokens.** New UI uses the colour tokens in
  `app/globals.css`, which carry the dark theme, rather than literal
  colours.
- **Every query on the site is checked.** Example, landing and tour
  queries live in the `lib/*Examples.json` files and are run by
  `npm test`. A query that cannot run today (planned syntax, host
  parameters, tables outside the sample catalog) is marked as such
  (`runs: false` in `landingExamples.json`, or the `planned` section
  of `languageExamples.json`), never left unchecked. Tour queries must
  run.
- **A visible change comes with screenshots.** When a PR changes how
  the site looks or behaves, show the owner before and after
  screenshots of each affected view in the session chat: before from
  `origin/main`, after from the branch, at the same viewport and
  state. A second worktree with a symlinked `node_modules` can run
  neither `next dev` nor `cf-build`; take the "before" shot in the
  main checkout instead: stash any uncommitted changes there, check
  out `origin/main` detached, (re)start `npm run dev`, take the
  shot, then check out the previous branch and pop the stash.
- **UI options put to the owner come with screenshots.** Show a
  screenshot of each option; uncommitted prototypes built only for
  these screenshots are fine before the owner approves a plan. When an option depends on the text the
  user types, first check it against the playground editor's input
  behaviour, such as auto-closed brackets.
- **Sticky cells need whole-pixel sizes.** Give rows and headers
  that stay stuck on scroll whole-pixel heights and offsets;
  fractional ones leave a 1px misalignment between sticky and
  non-sticky cells.
- **Changes to the language pipeline are announced first.** If web
  work needs a change under `python/nql/planner/`,
  `python/nql/exec/`, `python/nql/functions/` or `python/nql/values.py`,
  announce it to the language side before the PR
  merges, since open language branches build on that code. A child
  session raises it with its orchestrator, which tells the language
  orchestrator; without an orchestrator, tell the owner.

## Typography conventions

- Use HTML entities in JSX/TSX source, not literal Unicode characters (`&mdash;` not `—`, `&hellip;` not `…`, etc.). Entities are unambiguous when reading source code.
- Em-dashes are unspaced (`word&mdash;word`, not `word &mdash; word`).

## API routes

| Route | Notes |
|---|---|
| `POST /api/feedback` | Records feedback with its run's query and outcome; checks a Turnstile token |
| `GET  /api/health` | Liveness check |

<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->
