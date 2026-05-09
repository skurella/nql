"use client";

import Nav from "@/components/Nav";
import Playground from "@/components/Playground";

interface Props {
  initialQuery?: string;
}

export default function PlaygroundPage({ initialQuery }: Props) {
  return (
    <div>
      <Nav />
      <main>
        <section className="section">
          <div className="wrap">
            <span className="eyebrow">Interactive</span>
            <h2 className="sectionTitle">Try NQL in your browser.</h2>
            <p className="lead">
              Type any NQL expression and run it against the live interpreter. The compiler runs
              entirely in your browser via WebAssembly — no server round-trip.
            </p>
            <Playground initialQuery={initialQuery} />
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
