import { NextResponse } from "next/server";

import { hasD1Binding, queryStoreMode } from "@/lib/queryStore";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export function GET() {
  return NextResponse.json({
    ok: true,
    git_sha: process.env.GIT_SHA ?? "dev",
    compiler_runtime: "pyodide-wasm",
    query_store: queryStoreMode(),
    d1_binding: hasD1Binding(),
  });
}
