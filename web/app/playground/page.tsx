import { getCloudflareContext } from "@opennextjs/cloudflare";

import PlaygroundPage from "@/components/PlaygroundPage";
import { turnstileSiteKey, type TurnstileBindings } from "@/lib/turnstile";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export default function Page() {
  const env = (getCloudflareContext().env ?? {}) as TurnstileBindings;
  return <PlaygroundPage turnstileSiteKey={turnstileSiteKey(env)} />;
}
