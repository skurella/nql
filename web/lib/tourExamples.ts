import tourResults from "./.generated/tourResults.json";
import rawTour from "./tourExamples.json";

import type { HoverSpan } from "./typeHover";
import type { SchemaDisplayNode } from "./types";

// The tour's queries are in tourExamples.json. scripts/tour-results.mjs runs
// them at build time (after stage-assets) and records what the tour shows.
export interface TourExampleData {
  query: string;
  result: unknown;
  type: SchemaDisplayNode;
  /** The editor's hover types for the query. */
  spans: HoverSpan[];
}

export interface TourStepData {
  id: string;
  title: string;
  examples: TourExampleData[];
}

// The JSON import infers `type: string` where SchemaDisplayNode has a union.
const results = tourResults as {
  schema: SchemaDisplayNode[];
  examples: Record<string, Omit<TourExampleData, "query">>;
};

export const TOUR_STEPS: TourStepData[] = rawTour.steps.map((step) => ({
  ...step,
  examples: step.examples.map(({ query }) => {
    const recorded = results.examples[query];
    if (!recorded) throw new Error(`No recorded result for tour query ${JSON.stringify(query)}; run npm run stage-assets`);
    return { query, ...recorded };
  }),
}));

export const TOUR_SCHEMA = results.schema;
