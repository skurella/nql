import type { Metadata } from "next";

import { GuideIndex } from "@/components/GuideView";
import { guide } from "@/lib/.generated/guide";

export const metadata: Metadata = { title: "Docs — NQL", description: "How NQL and its tools work, page by page." };

export default function Page() {
  return <GuideIndex kind="docs" pages={guide.docs} lead="How NQL and its tools work, page by page." />;
}
