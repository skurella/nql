import type { Metadata } from "next";

import { GuideIndex } from "@/components/GuideView";
import { guide } from "@/lib/.generated/guide";

export const metadata: Metadata = { title: "Tutorials — NQL", description: "Short walks through real tasks, to follow along." };

export default function Page() {
  return <GuideIndex kind="tutorials" pages={guide.tutorials} lead="Short walks through real tasks, to follow along." />;
}
