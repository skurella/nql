import type { Metadata } from "next";
import { notFound } from "next/navigation";

import { GuidePageView } from "@/components/GuideView";
import { guide } from "@/lib/.generated/guide";

// Every page is built ahead; any other address is not found.
export const dynamicParams = false;

export function generateStaticParams() {
  return guide.docs.map(({ slug }) => ({ slug }));
}

type Props = { params: Promise<{ slug: string }> };

async function find({ params }: Props) {
  const { slug } = await params;
  return guide.docs.find((page) => page.slug === slug) ?? notFound();
}

export async function generateMetadata(props: Props): Promise<Metadata> {
  const page = await find(props);
  return { title: `${page.title} — NQL Docs`, description: page.summary };
}

export default async function Page(props: Props) {
  return <GuidePageView kind="docs" pages={guide.docs} page={await find(props)} />;
}
