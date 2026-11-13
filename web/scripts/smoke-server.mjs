/**
 * Serves the built worker (`npm run cf-build`) for the browser smoke test:
 * a fresh local D1 with the schema applied, and test-only secrets passed as
 * `wrangler dev --var` flags. Started by playwright.config.ts.
 *
 * Usage: node scripts/smoke-server.mjs <port> <password> <signing-key>
 */

import { spawn, spawnSync } from "child_process";
import { existsSync, rmSync } from "fs";
import { dirname, join } from "path";
import { fileURLToPath } from "url";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const wrangler = join(webDir, "node_modules/.bin/wrangler");
const stateDir = join(webDir, ".wrangler/smoke-state");
const [port, password, signingKey] = process.argv.slice(2);
const env = { ...process.env, WRANGLER_SEND_METRICS: "false" };

if (!existsSync(join(webDir, ".open-next/worker.js"))) {
  console.error("No built worker in .open-next/; run `npm run cf-build` first.");
  process.exit(1);
}

// A fresh database per run keeps the auth rate limit from tripping on
// repeated runs and leaves the developer's own local D1 alone.
rmSync(stateDir, { recursive: true, force: true });
const schema = spawnSync(
  wrangler,
  ["d1", "execute", "nql-playground", "--local", "--persist-to", stateDir, "--file=schema.sql"],
  { cwd: webDir, env, stdio: "inherit" },
);
if (schema.status !== 0) process.exit(schema.status ?? 1);

const server = spawn(
  wrangler,
  [
    "dev",
    "--ip", "127.0.0.1",
    "--port", port,
    "--persist-to", stateDir,
    "--var", `SPEC_PASSWORD:${password}`,
    "--var", `SPEC_SIGNING_KEY:${signingKey}`,
  ],
  { cwd: webDir, env, stdio: "inherit" },
);
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => server.kill(signal));
}
server.on("exit", (code) => process.exit(code ?? 0));
