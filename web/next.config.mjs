import { initOpenNextCloudflareForDev } from "@opennextjs/cloudflare";

/** @type {import('next').NextConfig} */
const nextConfig = {
  // Search engines should not index branch previews, served at <branch>.nql.dev.
  headers: async () => [
    {
      source: "/:path*",
      has: [{ type: "host", value: "(?!www\\.).+\\.nql\\.dev" }],
      headers: [{ key: "X-Robots-Tag", value: "noindex" }],
    },
  ],
};

initOpenNextCloudflareForDev();

export default nextConfig;
