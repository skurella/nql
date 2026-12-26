/**
 * The Docs and Tutorials pages as data, as scripts/stage-guide.mjs builds them
 * from rust/guide/ into lib/.generated/guide.ts. Everything that needs the
 * Markdown (parsing, highlighting, checking links) happens there, so the pages
 * only draw.
 *
 * No `@/` imports: the staging script and the tests read this directly.
 */

export type GuideKind = "docs" | "tutorials";

/** A piece of highlighted code: its text and the class that colours it, if any. */
export type CodeToken = [string, string | null];

export type Inline =
  | string
  | { kind: "code"; text: string }
  | { kind: "br" }
  | { kind: "em" | "strong" | "del"; children: Inline[] }
  | { kind: "link"; href: string; children: Inline[] };

export interface ConsoleCommand {
  /** The command as typed, without the `$ ` prompt: what the copy button copies. */
  command: string;
  /** The command highlighted; its text is `command`. */
  tokens: CodeToken[];
  /** What the command prints; empty when it prints nothing. */
  output: string;
}

export type Block =
  | { kind: "heading"; depth: number; id: string; children: Inline[] }
  | { kind: "paragraph"; children: Inline[] }
  | { kind: "list"; ordered: boolean; start: number; loose: boolean; items: Block[][] }
  | { kind: "table"; align: ("left" | "center" | "right" | null)[]; head: Inline[][]; rows: Inline[][][] }
  | { kind: "quote"; children: Block[] }
  | { kind: "rule" }
  /** `playground` is the query of an `nql playground` block. */
  | { kind: "code"; lang: string; tokens: CodeToken[]; playground: string | null }
  /** `output` before the first `$ ` line has no command. */
  | { kind: "console"; output: string; commands: ConsoleCommand[] };

export interface GuideHeading {
  depth: number;
  id: string;
  text: string;
}

export interface GuidePage {
  slug: string;
  title: string;
  summary: string;
  /** Groups the docs' sidebar; null for a page with none. */
  section: string | null;
  headings: GuideHeading[];
  blocks: Block[];
}

/** Each kind's pages in reading order: by section, then by `order`. */
export type Guide = Record<GuideKind, GuidePage[]>;
