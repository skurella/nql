import { NextRequest, NextResponse } from "next/server";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import { isRequestAuthenticated, type CloudflareBindings } from "@/lib/auth";
import { pythonRuntime } from "@/lib/.generated/pythonRuntime";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function GET(request: NextRequest) {
  const env = (getCloudflareContext().env ?? {}) as CloudflareBindings;
  const authorized = await isRequestAuthenticated(request, env);
  if (!authorized) {
    return NextResponse.json(
      { ok: false, error: "unauthorized" },
      { status: 401, headers: { "Cache-Control": "no-store" } },
    );
  }

  return NextResponse.json(
    { ok: true, files: pythonRuntime },
    { headers: { "Cache-Control": "no-store" } },
  );
}
