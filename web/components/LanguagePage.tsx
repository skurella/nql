import LanguageTour from "@/components/LanguageTour";
import Nav from "@/components/Nav";
import NqlCode from "@/components/NqlCode";
import { PLANNED_EXAMPLES, type FeatureExample } from "@/lib/languageExamples";

function ExampleCard({ ex }: { ex: FeatureExample }) {
  return (
    <div className="ovCard">
      <pre className="ovPre"><NqlCode code={ex.query} /></pre>
      {ex.comment ? (
        <div className="ovCardFooter">
          <span className="ovComment">{ex.comment}</span>
        </div>
      ) : null}
    </div>
  );
}

function FeatureBlock({ name, children }: { name: string; children: React.ReactNode }) {
  return (
    <div className="ovFeature">
      <div className="ovFeatureHeader">
        <h3 className="ovFeatureName">{name}</h3>
        {children}
      </div>
      <div className="ovExamples">
        {(PLANNED_EXAMPLES[name] ?? []).map((ex, i) => <ExampleCard key={i} ex={ex} />)}
      </div>
    </div>
  );
}

export default function LanguagePage() {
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
              NQL comprises only a few basic building blocks: scalars, lists, structs, paths,
              projections, and functions.
            </p>
            <LanguageTour />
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

              <FeatureBlock name="Prefix and running totals">
                <p className="prose">
                  <code>prefix(x, of: v, into: {"{"}&hellip;{"}"})</code> collects <code>v</code> from
                  the first row up to and including each row, and <code>into</code> reduces that list
                  to fields added to the row. <code>of</code> defaults to the row itself,{" "}
                  <code>into</code> to <code>{"{"}value: it{"}"}</code>.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Casts between structs">
                <p className="prose">
                  A <code>dynamic</code> value casts to a <code>struct</code> type. A value that
                  already has one struct type does not yet cast to another.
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
            <a href="/docs">Docs</a>
            <a href="/playground">Playground</a>
          </div>
        </div>
      </footer>
    </div>
  );
}
