# NQL Playground

Server-rendered Next.js shell with a browser-side NQL compiler, the Rust implementation in `../rust` built to WebAssembly. The Cloudflare Worker serves the site and stores feedback; it does not run queries.

## Prerequisites

- Node.js 18.17+ and npm
- A Rust toolchain with the `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`) and `wasm-bindgen-cli` at the version `../rust/Cargo.lock` pins (`cargo install wasm-bindgen-cli --version <version> --locked`): `npm run stage-assets` builds the compiler with them
- To run the tests: Python 3.12+ and [uv](https://docs.astral.sh/uv/), since some tests run the Python implementation through Pyodide and compare it with the Rust one

## Local Dev

From the repo root:

```sh
cd python
uv sync          # installs nql and lark; add --extra dev for pytest/pyright/ruff

cd ../web
npm install
npm run dev
```

The app runs on `http://localhost:3000`. Create `.dev.vars` from the example, which holds Cloudflare's Turnstile test keys for the feedback form; both `npm run dev` and `npm run preview` read it. Without the keys the feedback form is hidden, so copy it again if your `.dev.vars` predates them:

```sh
cp .dev.vars.example .dev.vars
```

Apply the schema to the local D1 database (one-time):

```sh
wrangler d1 execute nql-playground --local --file=schema.sql
```

## Architecture

- `app/page.tsx` (server component) renders the landing page, whose playground runs queries in the browser.
- `app/docs/` and `app/tutorials/` are built ahead from the Markdown of `rust/guide/`, which `scripts/stage-guide.mjs` turns into `lib/.generated/guide.ts`.
- `app/api/feedback/route.ts` stores feedback on a run, with the run's query and outcome, in D1. It checks a [Cloudflare Turnstile](https://developers.cloudflare.com/turnstile/) token, size limits and a honeypot field before storing anything.
- `lib/nqlCompilerClient.ts` runs in the browser. It imports the compiler's JS glue from `/nql/` (a static asset, not a route, so the browser compiles the wasm as it streams in) and exposes `runQuery` and `checkQuery`. `lib/nqlWasmRuntime.ts` holds the compiler's wrapper, which rebuilds the instance after a trap.
- `scripts/stage-assets.mjs` builds `rust/crates/nql-wasm`, runs `wasm-bindgen`, copies the wasm and glue into `public/nql/` under content-hashed names, and writes their URLs and the sample catalog to `lib/.generated/nqlWasm.ts`.
- `scripts/stage-test-assets.mjs` stages the Python implementation for the tests that run it through Pyodide (`tests/support/pyodideBridge.mjs`); the site does not use it.

## Commands

```sh
npm run stage-assets
npm run typecheck
npm run build
npm run cf-build
npm run preview
npm run deploy
npm run start
```

## Database

Feedback uses the `DB` D1 binding configured in `wrangler.jsonc`. Apply the schema if the database has not already been initialized:

```sh
wrangler d1 execute nql-playground --remote --file=schema.sql
```

## Secrets

The feedback form's Turnstile site key is public and set in `wrangler.jsonc`. Set its secret key with:

```sh
wrangler secret put TURNSTILE_SECRET_KEY
```

For local dev, `.dev.vars` holds Cloudflare's test keys instead.

## Sample Data

The catalog exposes two named entries:

| Name    | Shape                                                 |
| ------- | ----------------------------------------------------- |
| `books` | list of `{title, author, year, price, pages, rating}` |
| `store` | `{name, city, discount_rate, membership_fee}`         |

Click any example in the sidebar to load it into the editor, or type freely. Use Ctrl+Enter or Cmd+Enter to run.
