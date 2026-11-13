import { defineConfig, devices } from "@playwright/test";

import { SMOKE_PASSWORD, SMOKE_PORT, SMOKE_SIGNING_KEY } from "./smoke/env";

export default defineConfig({
  testDir: "smoke",
  workers: 1,
  retries: 0,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? [["list"], ["github"]] : "list",
  use: {
    baseURL: `http://127.0.0.1:${SMOKE_PORT}`,
    trace: "retain-on-failure",
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: `node scripts/smoke-server.mjs ${SMOKE_PORT} ${SMOKE_PASSWORD} ${SMOKE_SIGNING_KEY}`,
    url: `http://127.0.0.1:${SMOKE_PORT}/api/health`,
    reuseExistingServer: false,
    timeout: 120_000,
    stdout: "ignore",
    stderr: "pipe",
  },
});
