# NQL Playground

Server-rendered Next.js shell with a browser-side NQL compiler running on Pyodide. The Cloudflare Worker only handles auth, persistence, and feedback; it does not execute Python.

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

The app runs on `http://localhost:3000`. Create `.dev.vars` from the example and symlink it as `.env.local` (wrangler reads the former, Next.js reads the latter — same file):

```sh
cp .dev.vars.example .dev.vars
ln -s .dev.vars .env.local
# edit .dev.vars — see the file for instructions
```

Apply the schema to the local D1 database (one-time):

```sh
wrangler d1 execute nql-playground --local --file=schema.sql
```

## Architecture

- `app/page.tsx` (server component) checks the `nql_spec` cookie and renders either `LoginGate` or `Playground`.
- `app/api/auth/route.ts` accepts a password, rate-limits via the `auth_attempt` D1 table, and issues an HMAC-signed `nql_spec` cookie.
- `app/api/python/route.ts` returns the bundled NQL Python source manifest, gated by the cookie. The worker bundle holds the source as a generated TypeScript module so it never reaches unauthenticated clients.
- `app/api/run/route.ts` and `app/api/feedback/route.ts` log query runs and feedback to D1. Both require the cookie.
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

Query runs, feedback, and auth attempts use the `DB` D1 binding configured in `wrangler.jsonc`. Apply the schema if the database has not already been initialized:

```sh
wrangler d1 execute nql-playground --remote --file=schema.sql
```

## Clearing Rate-Limited Auth Attempts

If you get locked out during local dev (HTTP 429), clear the attempt log:

```sh
wrangler d1 execute nql-playground --local --command="DELETE FROM auth_attempt"
```

For production:

```sh
wrangler d1 execute nql-playground --remote --command="DELETE FROM auth_attempt WHERE ip = 'your-ip'"
```

## Secrets

Set production secrets with:

```sh
wrangler secret put SPEC_PASSWORD
wrangler secret put SPEC_SIGNING_KEY
```

For local dev, copy `.dev.vars.example` to `.dev.vars` and fill in values.

## Sample Data

The catalog exposes two named entries:

| Name    | Shape                                                 |
| ------- | ----------------------------------------------------- |
| `books` | list of `{title, author, year, price, pages, rating}` |
| `store` | `{name, city, discount_rate, membership_fee}`         |

Click any example in the sidebar to load it into the editor, or type freely. Use Ctrl+Enter or Cmd+Enter to run.
