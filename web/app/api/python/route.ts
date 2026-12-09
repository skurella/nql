import { NextResponse } from "next/server";

import { pythonRuntime } from "@/lib/.generated/pythonRuntime";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function GET() {
  return NextResponse.json(
    { ok: true, files: pythonRuntime },
    { headers: { "Cache-Control": "no-store" } },
  );
}
