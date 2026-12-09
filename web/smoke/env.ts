// Test-only values for the smoke server. They reach the worker as
// `wrangler dev --var` bindings at serve time and are never written to a file
// that `next build` reads, so they cannot end up in a bundle.
export const SMOKE_PORT = 8799;
// Cloudflare's Turnstile test site key; the smoke test stands in for
// Turnstile's script, so the widget never contacts Cloudflare.
export const SMOKE_TURNSTILE_SITE_KEY = "1x00000000000000000000AA";
