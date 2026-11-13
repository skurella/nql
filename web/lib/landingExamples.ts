import rawExamples from "./landingExamples.json";

// `runs: true` snippets are executed by scripts/check-examples.mjs; every
// snippet is checked by scripts/check-highlighting.mjs.
interface Snippet {
  runs: boolean;
  query: string;
}

type SnippetName = keyof typeof rawExamples.snippets;

export const PLAYGROUND_EXAMPLES: string[] = rawExamples.playground;

export function snippet(name: SnippetName): string {
  return (rawExamples.snippets[name] as Snippet).query;
}

// Indents every line but the first, for snippets embedded in host-language code.
export function indentTail(code: string, prefix: string): string {
  return code.split("\n").join(`\n${prefix}`);
}
