import { headers } from "next/headers";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import LoginGate from "@/components/LoginGate";
import Playground from "@/components/Playground";
import { isCookieAuthenticated, type CloudflareBindings } from "@/lib/auth";
import { schemaEntries } from "@/lib/sampleData";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export default async function Page() {
  const cookieHeader = (await headers()).get("cookie");
  const env = (getCloudflareContext().env ?? {}) as CloudflareBindings;
  const authenticated = await isCookieAuthenticated(cookieHeader, env);

  if (!authenticated) {
    return <LoginGate />;
  }
  return <Playground initialSchema={schemaEntries} />;
}
