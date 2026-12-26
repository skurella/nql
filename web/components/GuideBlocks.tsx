/** The blocks of a guide page (lib/guide.ts) as HTML. */

import Link from "next/link";

import CopyButton from "@/components/CopyButton";
import type { Block, CodeToken, ConsoleCommand, Inline } from "@/lib/guide";
import { playgroundHref } from "@/lib/playgroundLink";

const LANGUAGE_NAMES: Record<string, string> = {
  nql: "NQL", rust: "Rust", yaml: "YAML", json: "JSON", sql: "SQL", sh: "Shell", text: "Text",
};

export default function GuideBlocks({ blocks, tight = false }: { blocks: Block[]; tight?: boolean }) {
  return <>{blocks.map((block, i) => <GuideBlock key={i} block={block} tight={tight} />)}</>;
}

function GuideBlock({ block, tight }: { block: Block; tight: boolean }) {
  switch (block.kind) {
    case "heading": {
      const Heading = `h${block.depth}` as "h2" | "h3" | "h4" | "h5" | "h6";
      return (
        <Heading id={block.id} className="gdHeading">
          <Inlines inlines={block.children} />
          <a className="gdAnchor" href={`#${block.id}`} aria-label="Link to this section">#</a>
        </Heading>
      );
    }
    case "paragraph":
      // A tight list's items are their text, without paragraph spacing.
      return tight ? <Inlines inlines={block.children} /> : <p><Inlines inlines={block.children} /></p>;
    case "list": {
      const items = block.items.map((item, i) => <li key={i}><GuideBlocks blocks={item} tight={!block.loose} /></li>);
      return block.ordered ? <ol start={block.start}>{items}</ol> : <ul>{items}</ul>;
    }
    case "table":
      return (
        <div className="gdTableScroll" role="region" aria-label="Table" tabIndex={0}>
          <table>
            <thead>
              <tr>
                {block.head.map((cell, i) => (
                  <th key={i} scope="col" style={align(block.align[i])}><Inlines inlines={cell} /></th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((cell, i) => <td key={i} style={align(block.align[i])}><Inlines inlines={cell} /></td>)}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "quote":
      return <blockquote className="gdNote"><GuideBlocks blocks={block.children} /></blockquote>;
    case "rule":
      return <hr />;
    case "code":
      return (
        <figure className="gdCode codeBlock">
          <figcaption>
            <span>{LANGUAGE_NAMES[block.lang] ?? block.lang}</span>
            {block.playground !== null ? (
              <a className="gdPlayground" href={playgroundHref(block.playground)}>Open in playground →</a>
            ) : null}
          </figcaption>
          <pre tabIndex={0}><code><Tokens tokens={block.tokens} /></code></pre>
        </figure>
      );
    case "console":
      return (
        <div className="gdConsole codeBlock" role="group" aria-label="Terminal">
          {block.output !== "" ? <Output text={block.output} /> : null}
          {block.commands.map((command, i) => <Command key={i} command={command} />)}
        </div>
      );
  }
}

function Command({ command }: { command: ConsoleCommand }) {
  return (
    <div className="gdRun">
      <div className="gdCommand">
        <span className="gdPrompt" aria-hidden="true">$</span>
        <pre tabIndex={0}><code><Tokens tokens={command.tokens} /></code></pre>
        <CopyButton text={command.command} label="Copy command" />
      </div>
      {command.output !== "" ? <Output text={command.output} /> : null}
    </div>
  );
}

function Output({ text }: { text: string }) {
  return <pre className="gdOutput" tabIndex={0} aria-label="Output"><samp>{text}</samp></pre>;
}

function Tokens({ tokens }: { tokens: CodeToken[] }) {
  return <>{tokens.map(([text, name], i) => (name ? <span key={i} className={name}>{text}</span> : text))}</>;
}

function Inlines({ inlines }: { inlines: Inline[] }) {
  return (
    <>
      {inlines.map((inline, i) => {
        if (typeof inline === "string") return inline;
        switch (inline.kind) {
          case "code":
            return <code key={i}>{inline.text}</code>;
          case "br":
            return <br key={i} />;
          case "link": {
            const children = <Inlines inlines={inline.children} />;
            // Another page of the site changes in place; anything else is a plain link.
            return /^\/(docs|tutorials)\//.test(inline.href) ? (
              <Link key={i} href={inline.href}>{children}</Link>
            ) : (
              <a key={i} href={inline.href}>{children}</a>
            );
          }
          default: {
            const Tag = inline.kind;
            return <Tag key={i}><Inlines inlines={inline.children} /></Tag>;
          }
        }
      })}
    </>
  );
}

function align(value: "left" | "center" | "right" | null | undefined) {
  return value ? { textAlign: value } : undefined;
}
