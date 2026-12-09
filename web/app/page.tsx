import { getCloudflareContext } from "@opennextjs/cloudflare";

import LandingPage from "@/components/LandingPage";
import { turnstileSiteKey, type TurnstileBindings } from "@/lib/turnstile";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export default function Page() {
  const env = (getCloudflareContext().env ?? {}) as TurnstileBindings;
  return <LandingPage turnstileSiteKey={turnstileSiteKey(env)} />;
}
