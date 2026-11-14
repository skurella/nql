import rawTour from "./tourExamples.json";

import type { SchemaDisplayNode } from "./types";

// The tour's queries with their recorded results and result types, and the
// sample schema; tests/examples.test.mjs checks them against the interpreter.
export interface TourExampleData {
  query: string;
  result: unknown;
  type: SchemaDisplayNode;
}

export interface TourStepData {
  id: string;
  title: string;
  examples: TourExampleData[];
}

// The JSON import infers `type: string` where SchemaDisplayNode has a union.
const tour = rawTour as { steps: TourStepData[]; schema: SchemaDisplayNode[] };

export const TOUR_STEPS = tour.steps;
export const TOUR_SCHEMA = tour.schema;
