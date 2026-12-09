# NQL Playground

Server-rendered Next.js shell with a browser-side NQL compiler running on Pyodide. The Cloudflare Worker serves the site and stores feedback; it does not execute Python.

## Prerequisites

- Node.js 18.17+ and npm
- Python 3.12+ and [uv](https://docs.astral.sh/uv/)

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
- `app/api/python/route.ts` returns the bundled NQL Python source manifest, which the worker bundle holds as a generated TypeScript module.
- `app/api/feedback/route.ts` stores feedback on a run, with the run's query and outcome, in D1. It checks a [Cloudflare Turnstile](https://developers.cloudflare.com/turnstile/) token, size limits and a honeypot field before storing anything.
- `lib/nqlCompilerClient.ts` runs in the browser. It fetches `/api/python`, loads Pyodide from `/pyodide/`, mounts the NQL runtime, and exposes `runQuery`.
- `scripts/stage-assets.mjs` copies Pyodide runtime files into `public/pyodide/` and writes the bundled NQL Python source manifest to `lib/.generated/pythonRuntime.ts`.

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
