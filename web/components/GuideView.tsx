/**
 * The frame of a Docs or Tutorials page: skip link, navigation, the side column
 * on wide screens (menus above the text on narrow ones) and the text.
 */

import Link from "next/link";

import GuideBlocks from "@/components/GuideBlocks";
import Nav from "@/components/Nav";
import SideColumn from "@/components/SideColumn";
import type { GuideHeading, GuideKind, GuidePage } from "@/lib/guide";

const KIND_NAMES: Record<GuideKind, string> = { docs: "Docs", tutorials: "Tutorials" };

function GuideFrame({ side, children }: { side?: React.ReactNode; children: React.ReactNode }) {
  return (
    <div>
      <a className="skipLink" href="#content">Skip to content</a>
      <Nav />
      <div className={"wrap gdLayout" + (side ? " gdWithSide" : "")}>
        {side ? <SideColumn>{side}</SideColumn> : null}
        <main id="content" className="gdMain" tabIndex={-1}>{children}</main>
      </div>
    </div>
  );
}

/** A page's headings, the third level indented under the second. */
function Contents({ headings }: { headings: GuideHeading[] }) {
  return (
    <ul className="gdContents">
      {headings.filter((h) => h.depth <= 3).map((h) => (
        <li key={h.id} className={h.depth === 3 ? "gdSub" : undefined}><a href={`#${h.id}`}>{h.text}</a></li>
      ))}
    </ul>
  );
}

/** The docs' pages by section; the current one with its headings below it, if `contents`. */
export function DocsMenu({ pages, current, contents = false }: { pages: GuidePage[]; current: string | null; contents?: boolean }) {
  const sections = [...new Set(pages.map((page) => page.section))];
  return (
    <>
      {sections.map((section) => (
        <div key={section ?? ""} className="gdSection">
          {section !== null ? <p className="gdSectionName">{section}</p> : null}
          <ul>
            {pages.filter((page) => page.section === section).map((page) => (
              <li key={page.slug}>
                <Link href={`/docs/${page.slug}`} aria-current={page.slug === current ? "page" : undefined}>{page.title}</Link>
                {contents && page.slug === current && page.headings.length > 0 ? <Contents headings={page.headings} /> : null}
              </li>
            ))}
          </ul>
        </div>
      ))}
    </>
  );
}

export function GuideArticle({ kind, pages, page }: { kind: GuideKind; pages: GuidePage[]; page: GuidePage }) {
  const at = pages.findIndex((other) => other.slug === page.slug);
  const previous = pages[at - 1];
  const next = pages[at + 1];
  return (
    <article className="gdArticle">
      <span className="eyebrow">
        <Link href={`/${kind}`}>{KIND_NAMES[kind]}</Link>
        {page.section !== null ? ` · ${page.section}` : ""}
      </span>
      <h1 className="gdTitle">{page.title}</h1>
      <p className="gdSummary">{page.summary}</p>
      {page.headings.length > 0 ? (
        <details className="gdFold" key={page.slug}>
          <summary>On this page</summary>
          <nav aria-label="On this page"><Contents headings={page.headings} /></nav>
        </details>
      ) : null}
      <div className="gdBody">
        <GuideBlocks blocks={page.blocks} />
      </div>
      {previous || next ? (
        <nav className="gdSteps" aria-label="Previous and next pages">
          {previous ? (
            <Link className="gdPrevious" href={`/${kind}/${previous.slug}`} rel="prev">
              <span>← Previous</span>{previous.title}
            </Link>
          ) : null}
          {next ? (
            <Link className="gdNext" href={`/${kind}/${next.slug}`} rel="next">
              <span>Next →</span>{next.title}
            </Link>
          ) : null}
        </nav>
      ) : null}
    </article>
  );
}

export function GuidePageView({ kind, pages, page }: { kind: GuideKind; pages: GuidePage[]; page: GuidePage }) {
  const side =
    kind === "docs" ? (
      <nav aria-label="Docs pages"><DocsMenu pages={pages} current={page.slug} contents /></nav>
    ) : page.headings.length > 0 ? (
      <nav aria-label="On this page">
        <p className="gdSectionName">On this page</p>
        <Contents headings={page.headings} />
      </nav>
    ) : null;
  return (
    <GuideFrame side={side}>
      {kind === "docs" ? (
        <details className="gdFold" key={page.slug}>
          <summary>Docs menu</summary>
          <nav aria-label="Docs pages"><DocsMenu pages={pages} current={page.slug} /></nav>
        </details>
      ) : null}
      <GuideArticle kind={kind} pages={pages} page={page} />
    </GuideFrame>
  );
}

export function GuideIndex({ kind, pages, lead }: { kind: GuideKind; pages: GuidePage[]; lead: string }) {
  const sections = [...new Set(pages.map((page) => page.section))];
  return (
    <GuideFrame>
      <span className="eyebrow">{KIND_NAMES[kind]}</span>
      <h1 className="gdTitle">{KIND_NAMES[kind]}</h1>
      <p className="gdSummary">{lead}</p>
      {pages.length === 0 ? <p className="prose">No pages yet.</p> : null}
      {sections.map((section) => (
        <section key={section ?? ""} className="gdIndexSection">
          {section !== null ? <h2 className="gdSectionName">{section}</h2> : null}
          <ul className="gdCards">
            {pages.filter((page) => page.section === section).map((page) => (
              <li key={page.slug}>
                <Link className="card" href={`/${kind}/${page.slug}`}>
                  <span className="cardTitle">{page.title}</span>
                  <span className="prose">{page.summary}</span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </GuideFrame>
  );
}
