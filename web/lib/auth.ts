const TOKEN_TTL_SECONDS = 30 * 24 * 60 * 60;
const COOKIE_NAME = "nql_spec";
const RATE_LIMIT_WINDOW_SECONDS = 15 * 60;
const RATE_LIMIT_MAX_ATTEMPTS = 5;

type CloudflareBindings = CloudflareEnv & {
  SPEC_PASSWORD?: string;
  SPEC_SIGNING_KEY?: string;
};

export const SESSION_COOKIE_NAME = COOKIE_NAME;
export const SESSION_TTL_SECONDS = TOKEN_TTL_SECONDS;

export async function issueToken(signingKey: string): Promise<string> {
  const payload = { v: 1, exp: Math.floor(Date.now() / 1000) + TOKEN_TTL_SECONDS };
  const body = base64UrlEncode(new TextEncoder().encode(JSON.stringify(payload)));
  const signatureBytes = await hmacSha256(signingKey, body);
  return `${body}.${base64UrlEncode(signatureBytes)}`;
}

export async function verifyToken(token: string, signingKey: string): Promise<boolean> {
  try {
    const dot = token.indexOf(".");
    if (dot < 0) return false;
    const body = token.slice(0, dot);
    const providedSignature = base64UrlDecode(token.slice(dot + 1));
    const expectedSignature = await hmacSha256(signingKey, body);
    if (!constantTimeEqual(providedSignature, expectedSignature)) return false;
    const payload = JSON.parse(new TextDecoder().decode(base64UrlDecode(body))) as {
      exp?: number;
    };
    return typeof payload.exp === "number" && payload.exp > Math.floor(Date.now() / 1000);
  } catch {
    return false;
  }
}

export function parseCookie(cookieHeader: string | null, name: string): string | null {
  if (!cookieHeader) return null;
  for (const part of cookieHeader.split(";")) {
    const [rawName, ...rest] = part.split("=");
    if (rawName?.trim() === name) {
      return rest.join("=").trim();
    }
  }
  return null;
}

export async function isRequestAuthenticated(
  request: Request,
  bindings: CloudflareBindings,
): Promise<boolean> {
  return isCookieAuthenticated(request.headers.get("Cookie"), bindings);
}

export async function isCookieAuthenticated(
  cookieHeader: string | null,
  bindings: CloudflareBindings,
): Promise<boolean> {
  const signingKey = (bindings.SPEC_SIGNING_KEY as string | undefined) ?? process.env.SPEC_SIGNING_KEY ?? "dev-key";
  const token = parseCookie(cookieHeader, COOKIE_NAME);
  if (!token) return false;
  return verifyToken(token, signingKey);
}

export async function countRecentAuthAttempts(
  database: D1Database,
  ip: string,
  windowSeconds: number = RATE_LIMIT_WINDOW_SECONDS,
): Promise<number> {
  const cutoffSeconds = Math.floor(Date.now() / 1000) - windowSeconds;
  const row = await database
    .prepare("SELECT COUNT(*) AS count FROM auth_attempt WHERE ip = ? AND ts >= ?")
    .bind(ip, cutoffSeconds)
    .first<{ count: number }>();
  return row?.count ?? 0;
}

export async function recordAuthAttempt(database: D1Database, ip: string): Promise<void> {
  await database
    .prepare("INSERT INTO auth_attempt (ip, ts) VALUES (?, ?)")
    .bind(ip, Math.floor(Date.now() / 1000))
    .run();
}

export const RATE_LIMIT = {
  WINDOW_SECONDS: RATE_LIMIT_WINDOW_SECONDS,
  MAX_ATTEMPTS: RATE_LIMIT_MAX_ATTEMPTS,
};

async function hmacSha256(signingKey: string, message: string): Promise<Uint8Array> {
  const cryptoKey = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(signingKey),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const signature = await crypto.subtle.sign("HMAC", cryptoKey, new TextEncoder().encode(message));
  return new Uint8Array(signature);
}

function base64UrlEncode(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) {
    binary += String.fromCharCode(byte);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function base64UrlDecode(value: string): Uint8Array {
  let normalized = value.replace(/-/g, "+").replace(/_/g, "/");
  const remainder = normalized.length % 4;
  if (remainder) {
    normalized += "=".repeat(4 - remainder);
  }
  const binary = atob(normalized);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

function constantTimeEqual(left: Uint8Array, right: Uint8Array): boolean {
  if (left.length !== right.length) return false;
  let mismatch = 0;
  for (let index = 0; index < left.length; index += 1) {
    mismatch |= left[index] ^ right[index];
  }
  return mismatch === 0;
}

export type { CloudflareBindings };
