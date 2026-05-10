import rawExamples from "./languageExamples.json";

export interface FeatureExample {
  query: string;
  comment?: string;
}

interface RawSection {
  name: string;
  examples: FeatureExample[];
}

function toMap(sections: RawSection[]): Record<string, FeatureExample[]> {
  return Object.fromEntries(sections.map((s) => [s.name, s.examples]));
}

export const SUPPORTED_EXAMPLES: Record<string, FeatureExample[]> = toMap(
  rawExamples.supported as RawSection[]
);

export const PLANNED_EXAMPLES: Record<string, FeatureExample[]> = toMap(
  rawExamples.planned as RawSection[]
);
