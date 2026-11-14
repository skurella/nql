# AGENTS.md — web/

This file provides guidance to Claude Code and Codex when working in the `web/` directory (the Next.js landing page and playground, deployed to Cloudflare Workers via OpenNext).

## Dev commands

```sh
npm run dev          # Next.js dev server (fast iteration; reads .dev.vars)
npm run preview      # Cloudflare local preview via wrangler (reads .dev.vars; closest to prod)
npm run typecheck    # tsc --noEmit
npm test             # unit tests in tests/ (node:test); stages assets first
npm run deploy       # full build + wrangler deploy (requires CLOUDFLARE_API_TOKEN in env)
npm run test:smoke   # cf-build, then Playwright against wrangler dev (as CI does)
```

The smoke test (`smoke/`, `playwright.config.ts`) serves the built worker with a fresh
local D1 and test-only secrets passed as `--var` flags; it needs no `.dev.vars`. First
time locally: `npx playwright install chromium`.

`npm run stage-assets` copies Pyodide WASM files and packages the Python runtime into
`public/pyodide/` and `lib/.generated/pythonRuntime.ts`, then runs the language tour's
queries and records their results in `lib/.generated/tourResults.json` (a failing tour
query fails it; rerun it after editing `lib/tourExamples.json`). It runs automatically as a
`prebuild` hook when `next build` is called, so `npm run dev`, `npm run preview`, and
`npm run deploy` all trigger it. You rarely need to call it manually.

## Environment / secrets

| File | Read by | Purpose |
|---|---|---|
| `.dev.vars` | `next dev` (through `initOpenNextCloudflareForDev`), `wrangler dev` / `preview` | Local secrets |
| Cloudflare dashboard secrets | deployed Worker | Production secrets |

**Never put `SPEC_PASSWORD` or `SPEC_SIGNING_KEY` in any `.env*` file.** Next.js/esbuild
inlines `.env.local` values at build time; they get baked into the deployed Cloudflare
Worker bundle and shadow the real Cloudflare secrets at runtime. `opennextjs-cloudflare
build` also copies `.env`, `.env.local` and `.env.{production,development,test}[.local]`
into `.open-next/cloudflare/next-env.mjs`, so even `.env.development.local` ships in the
bundle.

## Cloudflare types (`cloudflare-env.d.ts`)

This file is gitignored (it's generated from `wrangler.jsonc`). It must exist before
building or typechecking, or TypeScript will not see Cloudflare bindings like `DB`.

```sh
npm run cf-typegen   # regenerate cloudflare-env.d.ts; requires CLOUDFLARE_API_TOKEN
```

CI runs this before `next build`. If you see `Property 'DB' does not exist on type
'CloudflareBindings'`, regenerate this file.

## Deployment

```sh
# Set secrets on the worker before first deploy (one-time):
wrangler secret put SPEC_PASSWORD --name nql-playground
wrangler secret put SPEC_SIGNING_KEY --name nql-playground

npm run deploy
```

`wrangler deploy` will prompt about custom domains (`nql.dev`, `www.nql.dev`) if they
point to another worker. Answer Y to cut over.

## Authentication in local testing

The local password is `nql` (from `.dev.vars`).

To generate a valid session token programmatically (e.g. for Playwright scripts):

```js
const crypto = require('crypto');
const signingKey = '<SPEC_SIGNING_KEY from .dev.vars>';
const payload = { v: 1, exp: Math.floor(Date.now() / 1000) + 86400 };
const b64url = buf => buf.toString('base64').replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
const body = b64url(Buffer.from(JSON.stringify(payload)));
const sig  = crypto.createHmac('sha256', signingKey).update(body).digest();
console.log(body + '.' + b64url(sig));
```

Set the result as cookie `nql_spec` on `localhost` (HttpOnly, SameSite=Lax, Path=/).

## Typography conventions

- Use HTML entities in JSX/TSX source, not literal Unicode characters (`&mdash;` not `—`, `&hellip;` not `…`, etc.). Entities are unambiguous when reading source code.
- Em-dashes are unspaced (`word&mdash;word`, not `word &mdash; word`).

## API routes

| Route | Auth required | Notes |
|---|---|---|
| `POST /api/auth` | — | Issues session cookie; needs D1 for rate-limiting |
| `GET  /api/python` | ✓ | Serves Python runtime files for client-side WASM |
| `POST /api/run` | ✓ | Logs a query run (execution happens in-browser) |
| `POST /api/feedback` | ✓ | Records feedback for a run |
| `GET  /api/health` | — | Liveness check |

<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->
