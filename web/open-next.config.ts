import { defineCloudflareConfig } from "@opennextjs/cloudflare";
import staticAssetsIncrementalCache from "@opennextjs/cloudflare/overrides/incremental-cache/static-assets-incremental-cache";

// The Docs and Tutorials pages are built ahead and served from the assets.
export default defineCloudflareConfig({ incrementalCache: staticAssetsIncrementalCache });
