import rawExamples from "./languageExamples.json";

export interface FeatureExample {
  query: string;
  comment?: string;
}

export interface FeatureSection {
  name: string;
  desc: string;
  examples: FeatureExample[];
}

export const SUPPORTED = rawExamples.supported as FeatureSection[];
export const PLANNED = rawExamples.planned as FeatureSection[];
