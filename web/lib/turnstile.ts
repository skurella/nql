// Cloudflare Turnstile guards the feedback form: the browser gets a token from
// Cloudflare's challenge, and /api/feedback checks it with Cloudflare before
// storing anything. The site key is public; the secret key is a worker secret.

export interface TurnstileBindings {
  TURNSTILE_SITE_KEY?: string;
  TURNSTILE_SECRET_KEY?: string;
}

export const TURNSTILE_SCRIPT_URL = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
const SITEVERIFY_URL = "https://challenges.cloudflare.com/turnstile/v0/siteverify";

/** The site key the widget renders with, or null where Turnstile is not set up. */
export function turnstileSiteKey(bindings: TurnstileBindings): string | null {
  return bindings.TURNSTILE_SITE_KEY ?? process.env.TURNSTILE_SITE_KEY ?? null;
}

/** The secret key /api/feedback verifies tokens with, or null where Turnstile is not set up. */
export function turnstileSecretKey(bindings: TurnstileBindings): string | null {
  return bindings.TURNSTILE_SECRET_KEY ?? process.env.TURNSTILE_SECRET_KEY ?? null;
}

/** What Cloudflare says of a token: "unavailable" when it could not be asked. */
export type TurnstileVerdict = "passed" | "failed" | "unavailable";

/** Asks Cloudflare about a token. A token passes once: Cloudflare rejects it the second time. */
export async function verifyTurnstileToken(
  secret: string,
  token: string,
  ip: string | undefined,
  fetchImpl: typeof fetch = fetch,
): Promise<TurnstileVerdict> {
  const form = new FormData();
  form.append("secret", secret);
  form.append("response", token);
  if (ip !== undefined) form.append("remoteip", ip);
  try {
    const response = await fetchImpl(SITEVERIFY_URL, { method: "POST", body: form });
    if (!response.ok) return "unavailable";
    const result = (await response.json()) as { success?: unknown };
    return result.success === true ? "passed" : "failed";
  } catch {
    return "unavailable";
  }
}
