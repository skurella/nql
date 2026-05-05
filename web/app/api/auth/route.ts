import { NextRequest, NextResponse } from "next/server";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import {
  RATE_LIMIT,
  SESSION_COOKIE_NAME,
  SESSION_TTL_SECONDS,
  countRecentAuthAttempts,
  issueToken,
  recordAuthAttempt,
  type CloudflareBindings,
} from "@/lib/auth";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function POST(request: NextRequest) {
  const env = (getCloudflareContext().env ?? {}) as CloudflareBindings;
  const database = env.DB;
  if (!database) {
    return NextResponse.json(
      { ok: false, error: "auth_unavailable" },
      { status: 503 },
    );
  }

  const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
  const recentAttempts = await countRecentAuthAttempts(database, ip);
  if (recentAttempts >= RATE_LIMIT.MAX_ATTEMPTS) {
    return NextResponse.json(
      { ok: false, error: "rate_limited" },
      { status: 429, headers: { "Retry-After": String(RATE_LIMIT.WINDOW_SECONDS) } },
    );
  }
  await recordAuthAttempt(database, ip);

  const body = (await request.json().catch(() => null)) as { password?: unknown } | null;
  const password = typeof body?.password === "string" ? body.password : "";
  const expectedPassword = (env.SPEC_PASSWORD as string | undefined) ?? process.env.SPEC_PASSWORD ?? "";

  if (!expectedPassword || !timingSafeEqual(password, expectedPassword)) {
    return NextResponse.json({ ok: false, error: "wrong_password" }, { status: 401 });
  }

  const signingKey = (env.SPEC_SIGNING_KEY as string | undefined) ?? process.env.SPEC_SIGNING_KEY ?? "dev-key";
  const token = await issueToken(signingKey);
  const isHttps = request.url.startsWith("https://");
  const cookieParts = [
    `${SESSION_COOKIE_NAME}=${token}`,
    "HttpOnly",
    "SameSite=Lax",
    "Path=/",
    `Max-Age=${SESSION_TTL_SECONDS}`,
  ];
  if (isHttps) {
    cookieParts.push("Secure");
  }

  return NextResponse.json(
    { ok: true },
    { headers: { "Set-Cookie": cookieParts.join("; ") } },
  );
}

function timingSafeEqual(left: string, right: string): boolean {
  if (left.length !== right.length) return false;
  let mismatch = 0;
  for (let index = 0; index < left.length; index += 1) {
    mismatch |= left.charCodeAt(index) ^ right.charCodeAt(index);
  }
  return mismatch === 0;
}
