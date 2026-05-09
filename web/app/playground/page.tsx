import { headers } from "next/headers";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import LoginGate from "@/components/LoginGate";
import PlaygroundPage from "@/components/PlaygroundPage";
import { isCookieAuthenticated, type CloudflareBindings } from "@/lib/auth";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export default async function Page({
  searchParams,
}: {
  searchParams: Promise<{ q?: string }>;
}) {
  const cookieHeader = (await headers()).get("cookie");
  const env = (getCloudflareContext().env ?? {}) as CloudflareBindings;
  const authenticated = await isCookieAuthenticated(cookieHeader, env);

  if (!authenticated) {
    return <LoginGate />;
  }

  const { q } = await searchParams;
  return <PlaygroundPage initialQuery={q} />;
}
