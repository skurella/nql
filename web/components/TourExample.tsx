"use client";

import { useState } from "react";

import Link from "next/link";

import NqlCode from "@/components/NqlCode";
import ResultGrid from "@/components/ResultGrid";
import { playgroundHref } from "@/lib/playgroundLink";
import type { SchemaDisplayNode } from "@/lib/types";

export interface TourExampleData {
  query: string;
  result: unknown;
  type: SchemaDisplayNode;
}

const TABS = [
  ["query", "Query"],
  ["result", "Result"],
] as const;

/**
 * A query and its recorded result in one pane. From 960px the two sit side by
 * side under column headers; below, they are tabs (CSS decides which, so there
 * is no hydration flip).
 */
export default function TourExample({ example }: { example: TourExampleData }) {
  const [tab, setTab] = useState<"query" | "result">("query");

  return (
    <div className="tourPane" data-tab={tab}>
      <div className="tourTabs" role="tablist">
        {TABS.map(([value, label]) => (
          <button
            key={value}
            type="button"
            role="tab"
            aria-selected={tab === value}
            className={"tabBtn" + (tab === value ? " active" : "")}
            onClick={() => setTab(value)}
          >
            {label}
          </button>
        ))}
      </div>
      <div className="tourHead tourHeadQuery">Query</div>
      <div className="tourHead tourHeadResult">Result</div>
      <pre className="tourQuery"><NqlCode code={example.query} /></pre>
      <div className="tourFoot">
        <Link className="tourTry" href={playgroundHref(example.query)}>
          Try it in the playground &rarr;
        </Link>
      </div>
      <div className="tourResult">
        <ResultGrid value={example.result} type={example.type} />
      </div>
    </div>
  );
}
