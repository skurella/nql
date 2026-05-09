"use client";

import Link from "next/link";

import Nav from "@/components/Nav";
import { SUPPORTED, PLANNED, type FeatureExample, type FeatureSection } from "@/lib/languageExamples";

function tryLink(query: string) {
  return `/playground?q=${encodeURIComponent(query)}`;
}

function ExampleCard({ ex, tryable }: { ex: FeatureExample; tryable: boolean }) {
  return (
    <div className="ovCard">
      <pre className="ovPre">{ex.query}</pre>
      <div className="ovCardFooter">
        {ex.comment ? <span className="ovComment">{ex.comment}</span> : <span />}
        {tryable && (
          <Link className="ovTryBtn" href={tryLink(ex.query)}>
            Try →
          </Link>
        )}
      </div>
    </div>
  );
}

function FeatureSection({ feature, tryable }: { feature: FeatureSection; tryable: boolean }) {
  return (
    <div className="ovFeature">
      <div className="ovFeatureHeader">
        <h3 className="ovFeatureName">{feature.name}</h3>
        <p className="prose">{feature.desc}</p>
      </div>
      <div className="ovExamples">
        {feature.examples.map((ex, i) => (
          <ExampleCard key={i} ex={ex} tryable={tryable} />
        ))}
      </div>
    </div>
  );
}

export default function LanguagePage() {
  return (
    <div>
      <Nav />

      <main>
        {/* ── Supported ────────────────────────────────────────────── */}
        <section className="section">
          <div className="wrap">
            <span className="eyebrow">Currently implemented</span>
            <h2 className="sectionTitle">Supported features.</h2>
            <p className="lead">
              Everything below parses, type-checks, and executes end-to-end in the
              browser. Click <strong>Try →</strong> to open an example in the playground.
            </p>
            <div className="ovList">
              {SUPPORTED.map((f) => (
                <FeatureSection key={f.name} feature={f} tryable />
              ))}
            </div>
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
              {PLANNED.map((f) => (
                <FeatureSection key={f.name} feature={f} tryable={false} />
              ))}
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
