// Test-only values for the smoke server. They reach the worker as
// `wrangler dev --var` bindings at serve time and are never written to a file
// that `next build` reads, so they cannot end up in a bundle.
export const SMOKE_PORT = 8799;
export const SMOKE_PASSWORD = "smoke-test-password";
export const SMOKE_SIGNING_KEY = "smoke-test-signing-key";
