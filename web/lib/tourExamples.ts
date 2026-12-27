import tourResults from "./.generated/tourResults";
import rawTour from "./tourExamples.json";

import type { SchemaDisplayNode, TypedSpan } from "./types";

// The tour's queries are in tourExamples.json. scripts/tour-results.mjs runs
// them at build time (after stage-assets) and records what the tour shows.
export interface TourExampleData {
  query: string;
  /** The same query in PostgreSQL, over flat tables; tests/tour-sql.test.mjs runs it. */
  sql?: string;
  result: unknown;
  type: SchemaDisplayNode;
  /** The editor's hover types for the query. */
  spans: TypedSpan[];
}

export interface TourStepData {
  id: string;
  title: string;
  examples: TourExampleData[];
}

export interface TourPartData {
  id: string;
  title: string;
  steps: TourStepData[];
}

// The recorded results are typed `unknown`.
const results = tourResults as {
  schema: SchemaDisplayNode[];
  examples: Record<string, Omit<TourExampleData, "query" | "sql">>;
};

function withResult({ query, sql }: { query: string; sql?: string }): TourExampleData {
  const recorded = results.examples[query];
  if (!recorded) throw new Error(`No recorded result for tour query ${JSON.stringify(query)}; run npm run stage-assets`);
  return { query, sql, ...recorded };
}

export const TOUR_PARTS: TourPartData[] = rawTour.parts.map((part) => ({
  ...part,
  steps: part.steps.map((step) => ({ ...step, examples: step.examples.map(withResult) })),
}));

export const TOUR_SCHEMA = results.schema;
