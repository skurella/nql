/**
 * Shareable playground links: `/playground#nql=<query>`. The query rides in
 * the fragment, so it never reaches the server or its logs. It is
 * form-encoded (`+` for a space) so URLSearchParams reads it back.
 *
 * No `@/` imports: `scripts/check-playground-link.mjs` imports this directly.
 */

// encodeURIComponent throws on these.
const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g;
// Legal in a fragment, and common in NQL: left raw so links stay readable.
const KEPT_RAW = /%(2C|3A|3B|40|2F|3F|24)/g; // , : ; @ / ? $

export function playgroundHref(query: string): string {
  let encoded = encodeURIComponent(query.replace(LONE_SURROGATE, "\uFFFD"))
    .replace(/%20/g, "+")
    .replace(KEPT_RAW, (_, hex: string) => String.fromCharCode(parseInt(hex, 16)));
  // Linkifiers in chat and mail drop trailing punctuation such as `)`.
  const last = encoded.at(-1);
  if (last && !/[A-Za-z0-9]/.test(last)) {
    encoded = encoded.slice(0, -1) + (last === "+" ? "%20" : "%" + last.charCodeAt(0).toString(16).toUpperCase());
  }
  return `/playground#nql=${encoded}`;
}

/** The query in a `location.hash`, or null. Untrusted: use only as editor text. */
export function queryFromHash(hash: string): string | null {
  return new URLSearchParams(hash.slice(1)).get("nql") || null;
}
