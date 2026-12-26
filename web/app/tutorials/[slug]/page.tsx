import type { Metadata } from "next";
import { notFound } from "next/navigation";

import { GuidePageView } from "@/components/GuideView";
import { guide } from "@/lib/.generated/guide";

// Every page is built ahead; any other address is not found.
export const dynamicParams = false;

export function generateStaticParams() {
  return guide.tutorials.map(({ slug }) => ({ slug }));
}

type Props = { params: Promise<{ slug: string }> };

async function find({ params }: Props) {
  const { slug } = await params;
  return guide.tutorials.find((page) => page.slug === slug) ?? notFound();
}

export async function generateMetadata(props: Props): Promise<Metadata> {
  const page = await find(props);
  return { title: `${page.title} — NQL Tutorials`, description: page.summary };
}

export default async function Page(props: Props) {
  return <GuidePageView kind="tutorials" pages={guide.tutorials} page={await find(props)} />;
}
