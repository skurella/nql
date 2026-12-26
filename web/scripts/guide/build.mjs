/**
 * Reads the guide's Markdown (docs/*.md and tutorials/*.md under one folder)
 * into the data lib/guide.ts describes. `marked` splits the Markdown; this
 * checks the frontmatter, resolves the links between pages and highlights the
 * code. Every problem is collected and thrown together, as `file: problem`.
 */

import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { marked } from "marked";

import { highlight, highlightCommand, LANGUAGES } from "./highlight.mjs";

const repoDirectory = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const GITHUB_BLOB = "https://github.com/skurella/nql/blob/main/";
const KINDS = ["docs", "tutorials"];
// `rust-crate` and `needs` are for the test of the pages' examples (rust/guide/README.md).
const TEST_KEYS = ["rust-crate", "needs"];
const FRONTMATTER_KEYS = ["title", "summary", "order", "section", ...TEST_KEYS];
const SLUG = /^[a-z0-9][a-z0-9-]*$/;

/** The guide under `directory`; a missing folder has no pages. */
export function buildGuide(directory) {
  const root = path.resolve(directory);
  const problems = [];
  const pages = [];
  for (const kind of KINDS) {
    const folder = path.join(root, kind);
    if (!existsSync(folder)) continue;
    for (const name of readdirSync(folder).sort()) {
      if (!name.endsWith(".md")) continue;
      pages.push(readPage(path.join(folder, name), kind, problems));
    }
  }

  const byFile = new Map(pages.map((page) => [page.file, page]));
  for (const page of pages) resolveLinks(page, byFile, problems);

  if (problems.length > 0) throw new Error(`The guide has ${problems.length} problem(s):\n  ${problems.join("\n  ")}`);

  return Object.fromEntries(KINDS.map((kind) => [kind, readingOrder(pages.filter((page) => page.kind === kind))]));
}

/** By `order` then title, with each section's pages together, at its first page. */
function readingOrder(pages) {
  const sorted = [...pages].sort((a, b) => a.order - b.order || a.title.localeCompare(b.title));
  const sections = [...new Set(sorted.map((page) => page.section))];
  return sections
    .flatMap((section) => sorted.filter((page) => page.section === section))
    .map(({ slug, title, summary, section, headings, blocks }) => ({ slug, title, summary, section, headings, blocks }));
}

function readPage(file, kind, problems) {
  const label = path.relative(repoDirectory, file);
  const problem = (message) => problems.push(`${label}: ${message}`);
  const slug = path.basename(file, ".md");
  if (!SLUG.test(slug)) problem("the file name must be lowercase letters, digits and hyphens, as it is the page's address");

  const source = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  const { frontmatter, body } = splitFrontmatter(source, problem);

  const context = { problem, headings: [], ids: new Map(), links: [] };
  const tokens = marked.lexer(body, { gfm: true });
  // A leading `# Title` repeats the frontmatter's title, which heads the page.
  const first = tokens.findIndex((token) => token.type !== "space");
  if (tokens[first]?.type === "heading" && tokens[first].depth === 1) tokens.splice(first, 1);
  const blocks = readBlocks(tokens, context);

  return { file, label, kind, slug, ...frontmatter, headings: context.headings, blocks, ids: new Set(context.headings.map((h) => h.id)), links: context.links };
}

/** `key: value` lines between `---` lines. */
function splitFrontmatter(source, problem) {
  const match = source.match(/^---\n([\s\S]*?)\n---(?:\n|$)/);
  const frontmatter = { title: "", summary: "", order: 0, section: null };
  if (!match) {
    problem("no frontmatter (a block between `---` lines at the top)");
    return { frontmatter, body: source };
  }
  const seen = new Set();
  for (const line of match[1].split("\n")) {
    if (line.trim() === "" || line.startsWith("#")) continue;
    const entry = line.match(/^([A-Za-z][\w-]*):\s*(.*?)\s*$/);
    if (!entry) {
      problem(`frontmatter line is not \`key: value\`: ${line}`);
      continue;
    }
    const [, key, raw] = entry;
    if (!FRONTMATTER_KEYS.includes(key)) problem(`unknown frontmatter key \`${key}\``);
    else if (seen.has(key)) problem(`frontmatter key \`${key}\` appears twice`);
    seen.add(key);
    const value = unquote(raw, problem);
    if (key === "order") {
      if (!/^-?\d+$/.test(value)) problem(`\`order\` is not a whole number: ${raw}`);
      frontmatter.order = Number(value);
    } else if (!TEST_KEYS.includes(key)) {
      frontmatter[key] = value;
    }
  }
  for (const key of ["title", "summary", "order"]) {
    if (!seen.has(key)) problem(`frontmatter has no \`${key}\``);
  }
  for (const key of ["title", "summary"]) {
    if (seen.has(key) && frontmatter[key] === "") problem(`frontmatter \`${key}\` is empty`);
  }
  return { frontmatter, body: source.slice(match[0].length) };
}

function unquote(raw, problem) {
  if (raw.startsWith('"')) {
    try {
      return JSON.parse(raw);
    } catch {
      problem(`a quoted frontmatter value does not close: ${raw}`);
      return raw;
    }
  }
  if (raw.startsWith("'") && raw.endsWith("'") && raw.length > 1) return raw.slice(1, -1).replace(/''/g, "'");
  return raw;
}

function readBlocks(tokens, context) {
  const blocks = [];
  for (const token of tokens) {
    switch (token.type) {
      case "space":
      case "def":
        break;
      case "heading": {
        const children = readInlines(token.tokens, context);
        const text = plainText(children);
        const id = headingId(text, context.ids);
        const depth = Math.max(token.depth, 2);
        context.headings.push({ depth, id, text });
        blocks.push({ kind: "heading", depth, id, children });
        break;
      }
      case "paragraph":
      // A tight list item's text.
      case "text":
        blocks.push({ kind: "paragraph", children: readInlines(token.tokens ?? [token], context) });
        break;
      case "list":
        blocks.push({
          kind: "list",
          ordered: token.ordered,
          start: token.ordered ? Number(token.start) : 1,
          loose: token.loose,
          items: token.items.map((item) => readBlocks(item.tokens, context)),
        });
        break;
      case "table":
        blocks.push({
          kind: "table",
          align: token.align,
          head: token.header.map((cell) => readInlines(cell.tokens, context)),
          rows: token.rows.map((row) => row.map((cell) => readInlines(cell.tokens, context))),
        });
        break;
      case "blockquote":
        blocks.push({ kind: "quote", children: readBlocks(token.tokens, context) });
        break;
      case "hr":
        blocks.push({ kind: "rule" });
        break;
      case "code":
        blocks.push(readCode(token, context));
        break;
      case "html":
        if (!isComment(token.text)) context.problem(`HTML is not supported: ${token.text.trim().slice(0, 60)}`);
        break;
      default:
        context.problem(`unsupported Markdown: ${token.type}`);
    }
  }
  return blocks;
}

const isComment = (html) => /^(?:\s*<!--[\s\S]*?-->)+\s*$/.test(html);

function readInlines(tokens, context) {
  const inlines = [];
  for (const token of tokens) {
    switch (token.type) {
      case "text":
        if (token.tokens) inlines.push(...readInlines(token.tokens, context));
        else inlines.push(decodeEntities(token.text));
        break;
      case "escape":
        inlines.push(token.text);
        break;
      case "codespan":
        inlines.push({ kind: "code", text: token.text });
        break;
      case "br":
        inlines.push({ kind: "br" });
        break;
      case "em":
      case "strong":
      case "del":
        inlines.push({ kind: token.type, children: readInlines(token.tokens, context) });
        break;
      case "link": {
        const link = { kind: "link", href: token.href, children: readInlines(token.tokens, context) };
        context.links.push(link);
        inlines.push(link);
        break;
      }
      case "html":
        if (!isComment(token.text)) context.problem(`HTML is not supported (write code in backticks): ${token.text.trim()}`);
        break;
      default:
        context.problem(`unsupported Markdown: ${token.type}`);
    }
  }
  return inlines;
}

const ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0", mdash: "—", ndash: "–", hellip: "…", rarr: "→", larr: "←" };

function decodeEntities(text) {
  return text.replace(/&(#x[0-9a-fA-F]+|#\d+|\w+);/g, (whole, name) => {
    if (name.startsWith("#x")) return String.fromCodePoint(parseInt(name.slice(2), 16));
    if (name.startsWith("#")) return String.fromCodePoint(Number(name.slice(1)));
    return ENTITIES[name] ?? whole;
  });
}

export function plainText(inlines) {
  return inlines
    .map((inline) => {
      if (typeof inline === "string") return inline;
      if (inline.kind === "code") return inline.text;
      if (inline.kind === "br") return " ";
      return plainText(inline.children);
    })
    .join("");
}

/** The anchor GitHub gives a heading, so a link works there and on the site. */
function headingId(text, ids) {
  const base = text.toLowerCase().replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "").replace(/ /g, "-") || "section";
  let id = base;
  for (let n = ids.get(base) ?? 0; ids.has(id); ) id = `${base}-${++n}`;
  ids.set(id, 0);
  return id;
}

function readCode(token, context) {
  const [lang = "", ...flags] = (token.lang ?? "").trim().split(/\s+/);
  const code = token.text;
  if (lang === "console") {
    for (const flag of flags) if (flag !== "no-run") context.problem(`unknown flag on a console block: ${flag}`);
    return readConsole(code, context);
  }
  const name = lang === "bash" || lang === "shell" ? "sh" : lang === "" ? "text" : lang;
  if (!LANGUAGES.includes(name)) context.problem(`unknown code block language: ${lang}`);
  // `nql playground` asks for the link; `rust ignore` and the like are the tests' business.
  const known = { nql: ["playground"], rust: ["ignore", "no_run", "should_panic", "compile_fail"] }[name] ?? [];
  for (const flag of flags) if (!known.includes(flag)) context.problem(`unknown flag on a ${name} block: ${flag}`);
  // Lines starting `# ` in a Rust doc test are compiled but not shown, as rustdoc does.
  const shown = name === "rust" ? code.split("\n").filter((line) => !/^\s*#(?: |$)/.test(line)).join("\n") : code;
  return { kind: "code", lang: name, tokens: highlight(name, shown), playground: flags.includes("playground") ? shown : null };
}

/** `$ ` lines are commands; what follows one, up to the next, is its output. */
function readConsole(code, context) {
  const commands = [];
  const before = [];
  const lines = code.split("\n");
  for (let i = 0; i < lines.length; i++) {
    if (lines[i] !== "$" && !lines[i].startsWith("$ ")) {
      (commands.at(-1)?.output ?? before).push(lines[i]);
      continue;
    }
    let command = lines[i].slice(2);
    // A command goes on while a quote, a here-document or a trailing `\` is open.
    while (isOpen(command) && i + 1 < lines.length) command += `\n${lines[++i]}`;
    if (isOpen(command)) context.problem(`a console command does not end: ${command.split("\n")[0]}`);
    commands.push({ command, output: [] });
  }
  return {
    kind: "console",
    output: before.join("\n"),
    commands: commands.map(({ command, output }) => ({ command, tokens: highlightCommand(command), output: output.join("\n") })),
  };
}

function isOpen(command) {
  const heredoc = command.match(/<<-?\s*(['"]?)(\w+)\1/);
  if (heredoc) return !command.split("\n").slice(1).includes(heredoc[2]);
  let quote = null;
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (quote === null) {
      if (c === "\\") i++;
      else if (c === "'" || c === '"') quote = c;
      else if (c === "#" && /(^|\s)$/.test(command.slice(0, i))) {
        const end = command.indexOf("\n", i);
        i = end === -1 ? command.length : end;
      }
    } else if (c === quote) quote = null;
    else if (c === "\\" && quote === '"') i++;
  }
  return quote !== null || /(^|[^\\])(\\\\)*\\$/.test(command);
}

/** Rewrites each link's href to where it leads on the site, or reports it broken. */
function resolveLinks(page, byFile, problems) {
  for (const link of page.links) {
    const { href } = link;
    const broken = (why) => problems.push(`${page.label}: broken link ${href}: ${why}`);
    if (/^(?:https?:|mailto:)/i.test(href) || href.startsWith("/")) continue;
    if (/^[a-z][\w+.-]*:/i.test(href)) {
      broken("only http, https and mailto addresses may have a scheme");
      continue;
    }
    const hashAt = href.indexOf("#");
    const target = hashAt === -1 ? href : href.slice(0, hashAt);
    const anchor = hashAt === -1 ? "" : href.slice(hashAt + 1);
    const file = target === "" ? page.file : path.resolve(path.dirname(page.file), decodeURI(target));
    const other = byFile.get(file);
    if (other) {
      if (anchor !== "" && !other.ids.has(anchor)) broken(`no heading with the anchor #${anchor}`);
      const hash = anchor === "" ? "" : `#${anchor}`;
      link.href = target === "" ? hash || "#content" : `/${other.kind}/${other.slug}${hash}`;
    } else if (existsSync(file) && file.startsWith(repoDirectory + path.sep)) {
      // A file of the repository that is not a page is read on GitHub.
      const relative = path.relative(repoDirectory, file).split(path.sep).join("/");
      const url = statSync(file).isDirectory() ? GITHUB_BLOB.replace("/blob/", "/tree/") : GITHUB_BLOB;
      link.href = url + relative + (anchor === "" ? "" : `#${anchor}`);
    } else {
      broken("no such file");
    }
  }
}
