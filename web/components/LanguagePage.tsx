import Link from "next/link";

import LanguageTour, { type TourLayout } from "@/components/LanguageTour";
import Nav from "@/components/Nav";
import NqlCode from "@/components/NqlCode";
import { SUPPORTED_EXAMPLES, PLANNED_EXAMPLES, type FeatureExample } from "@/lib/languageExamples";
import { playgroundHref } from "@/lib/playgroundLink";

function ExampleCard({ ex, tryable }: { ex: FeatureExample; tryable: boolean }) {
  return (
    <div className="ovCard">
      <pre className="ovPre"><NqlCode code={ex.query} /></pre>
      <div className="ovCardFooter">
        {ex.comment ? <span className="ovComment">{ex.comment}</span> : <span />}
        {tryable && (
          <Link className="ovTryBtn" href={playgroundHref(ex.query)}>
            Try &rarr;
          </Link>
        )}
      </div>
    </div>
  );
}

function ExampleGrid({ name, tryable }: { name: string; tryable: boolean }) {
  const map = tryable ? SUPPORTED_EXAMPLES : PLANNED_EXAMPLES;
  const examples = map[name] ?? [];
  return (
    <div className="ovExamples">
      {examples.map((ex: FeatureExample, i: number) => <ExampleCard key={i} ex={ex} tryable={tryable} />)}
    </div>
  );
}

function FeatureBlock({ name, children, tryable }: { name: string; children: React.ReactNode; tryable: boolean }) {
  return (
    <div className="ovFeature">
      <div className="ovFeatureHeader">
        <h3 className="ovFeatureName">{name}</h3>
        {children}
      </div>
      <ExampleGrid name={name} tryable={tryable} />
    </div>
  );
}

export default function LanguagePage({ layout }: { layout?: TourLayout }) {
  return (
    <div>
      <Nav />

      <main>
        {/* ── Tour ───────────────────────────────────────────────── */}
        <section className="section">
          <div className="wrap">
            <span className="eyebrow">Language tour</span>
            <h2 className="sectionTitle">A small core that composes.</h2>
            <p className="lead">
              Each step builds on the one before. The results below are produced by the
              interpreter; click <strong>Try &rarr;</strong> to run any example in the playground.
            </p>
            <LanguageTour layout={layout} />
          </div>
        </section>

        <div className="rule" />

        {/* ── Planned ──────────────────────────────────────────────── */}
        <section className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Roadmap</span>
            <h2 className="sectionTitle">Planned features.</h2>
            <p className="lead">
              These are designed and specified but not yet implemented in the interpreter.
            </p>
            <div className="ovList">

              <FeatureBlock name="Ordering and slicing" tryable={false}>
                <p className="prose">
                  <code>sort(x, by: key)</code> produces an <code>ordered_table</code>&mdash;a
                  first-class type that statically gates order-dependent operations like slicing.
                  Wrap a key in <code>desc()</code> to sort in descending order.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Nullability" tryable={false}>
                <p className="prose">
                  Non-nullable by default. <code>T?</code> marks a nullable type. Null propagates
                  automatically through any expression. Resolution is always deliberate.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Union" tryable={false}>
                <p className="prose">
                  <code>union(a, b)</code> combines tables, keeping duplicates. Pass{" "}
                  <code>unique: true</code> to drop them.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Flatten (lateral unnest)" tryable={false}>
                <p className="prose">
                  <code>flatten(x, nested_table)</code> laterally unnests a nested table, propagating
                  outer fields into each inner row. Enables the window function pattern without
                  frame clause syntax.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Prefix and running totals" tryable={false}>
                <p className="prose">
                  <code>prefix(x, of: v, into: {"{"}&hellip;{"}"})</code> collects <code>v</code> from
                  the first row up to and including each row, and <code>into</code> reduces that list
                  to fields added to the row. <code>of</code> defaults to the row itself,{" "}
                  <code>into</code> to <code>{"{"}value: it{"}"}</code>.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Recursive traversal" tryable={false}>
                <p className="prose">
                  <code>recurse(start, step)</code> applies a step function repeatedly from a
                  starting node, always producing an <code>ordered_table</code>. Supports BFS/DFS,
                  depth annotation, and cycle detection.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Naming values" tryable={false}>
                <p className="prose">
                  <code>x | name =&gt; body</code>{" "}names a value for the body, making it
                  referenceable inside nested scopes.
                </p>
              </FeatureBlock>

            </div>
          </div>
        </section>
      </main>

      <footer className="footer">
        <div className="footerInner">
          <div className="footerLogo">nql</div>
          <div className="footerLinks">
            <a href="https://github.com/skurella/nql" target="_blank" rel="noopener noreferrer">GitHub</a>
            <a href="/language">Language</a>
            <a href="/playground">Playground</a>
          </div>
        </div>
      </footer>
    </div>
  );
}
