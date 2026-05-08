"use client";

import { useEffect, useRef, useState } from "react";

import Playground from "@/components/Playground";
import type { SchemaEntry } from "@/lib/types";

interface Props {
  initialSchema: SchemaEntry[];
}

function NqlHeroExample() {
  return (
    <pre>
      <span className="sf">customer</span>{"{\n"}
      {"  "}<span className="sf">name</span>{",\n"}
      {"  "}<span className="sf">order_count</span>{":    .order.count(),\n"}
      {"  "}<span className="sf">items_total</span>{":    .order.flatten(.order_item)\n                    .sum(price * quantity),\n"}
      {"  "}<span className="sf">shipping_total</span>{": .order.flatten(.shipment)\n                    .sum(cost)\n"}
      {"}"}
    </pre>
  );
}

export default function LandingPage({ initialSchema }: Props) {
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [heroTab, setHeroTab] = useState<"nql" | "sql-bad" | "sql-good">("nql");
  const fadeRootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const root = fadeRootRef.current;
    if (!root) return;
    const io = new IntersectionObserver(
      (entries) => entries.forEach((e) => { if (e.isIntersecting) e.target.classList.add("in"); }),
      { threshold: 0.07 }
    );
    root.querySelectorAll(".fadeUp").forEach((el) => io.observe(el));
    return () => io.disconnect();
  }, []);

  function closeDrawer() {
    setDrawerOpen(false);
  }

  return (
    <div ref={fadeRootRef}>
      {/* ── Nav ─────────────────────────────────────────────────── */}
      <nav className="nav">
        <div className="navBar">
          <a className="navLogo" href="#hero">nql</a>
          <div className="navLinks">
            <a className="navLink" href="#problem">Why NQL</a>
            <a className="navLink" href="#language">Language</a>
            <a className="navLink" href="#playground">Playground</a>
            <a className="navLink" href="#roadmap">Roadmap</a>
          </div>
          <div className="navSpacer" />
          <a
            className="navGh"
            href="https://github.com/skurella/nql"
            target="_blank"
            rel="noopener noreferrer"
          >
            <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
              <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z"/>
            </svg>
            GitHub
          </a>
          <button
            className={"navHamburger" + (drawerOpen ? " open" : "")}
            aria-label="Toggle menu"
            aria-expanded={drawerOpen}
            onClick={() => setDrawerOpen((v) => !v)}
          >
            <span /><span /><span />
          </button>
        </div>
        <div className={"navDrawer" + (drawerOpen ? " open" : "")}>
          <a href="#problem" onClick={closeDrawer}>Why NQL</a>
          <a href="#language" onClick={closeDrawer}>Language</a>
          <a href="#playground" onClick={closeDrawer}>Playground</a>
          <a href="#roadmap" onClick={closeDrawer}>Roadmap</a>
          <a href="https://github.com/skurella/nql" target="_blank" rel="noopener noreferrer">GitHub ↗</a>
        </div>
      </nav>

      <main>
        {/* ── Hero ────────────────────────────────────────────────── */}
        <div id="hero" className="hero">
          <div className="wrap">
            <div className="grid-2">
              <div className="fadeUp">
                <div style={{ marginBottom: "1rem" }}>
                  <span className={"badge badgeBlue"}>Early Preview</span>
                </div>
                <h1 className="heroTitle">
                  Query nested data<br />
                  <span className="accent">the way you think.</span>
                </h1>
                <p className="heroSub">
                  NQL is a typed query language built for structured, nested data.
                  Structs are first-class values. Scope is explicit. Fan-out hazards are structurally impossible.
                </p>
                <div className="heroActions">
                  <a href="#playground" className="btn btnPrimary">Try the playground</a>
                  <a href="#language" className="btn btnGhost">Language tour</a>
                  <a
                    href="https://github.com/skurella/nql"
                    target="_blank"
                    rel="noopener noreferrer"
                    className={"btn btnGhost heroBtnGh"}
                  >
                    GitHub ↗
                  </a>
                </div>
              </div>

              <div className="fadeUp" style={{ transitionDelay: "80ms" }}>
                <div className="heroCodeMeta">
                  <span className="heroCodeLabel">Lifetime spend per customer</span>
                  <span className={"badge badgeGreen"}>No cross-product</span>
                </div>
                <div className="tabbedCode">
                  <div className="tabBar">
                    {(["nql", "sql-bad", "sql-good"] as const).map((tab) => (
                      <button
                        key={tab}
                        className={"tabBtn" + (heroTab === tab ? " active" : "")}
                        onClick={() => setHeroTab(tab)}
                      >
                        {tab === "nql" ? "NQL" : tab === "sql-bad" ? "SQL (naive)" : "SQL (correct)"}
                      </button>
                    ))}
                  </div>
                  <div className={"tabPanel" + (heroTab === "nql" ? " active" : "")}>
                    <NqlHeroExample />
                  </div>
                  <div className={"tabPanel" + (heroTab === "sql-bad" ? " active" : "")}>
                    <pre><span className="sc">{"-- ✗ Wrong: joins produce a cross-product.\n-- An order with 3 items × 2 shipments = 6 rows,\n-- so every SUM is silently inflated."}</span>{"\n"}<span className="sk">SELECT</span>{" c.name,\n       "}<span className="sk">COUNT</span>{"("}<span className="sk">DISTINCT</span>{" o.id)      "}<span className="sk">AS</span>{" order_count,\n       "}<span className="sk">SUM</span>{"(i.price * i.quantity) "}<span className="sk">AS</span>{" items_total,\n       "}<span className="sk">SUM</span>{"(s.cost)               "}<span className="sk">AS</span>{" shipping_total\n"}<span className="sk">FROM</span>{"   customer c\n"}<span className="sk">JOIN</span>{"   orders o     "}<span className="sk">ON</span>{" o.customer_id = c.id\n"}<span className="sk">JOIN</span>{"   order_item i "}<span className="sk">ON</span>{" i.order_id    = o.id\n"}<span className="sk">JOIN</span>{"   shipment s   "}<span className="sk">ON</span>{" s.order_id    = o.id\n"}<span className="sk">GROUP  BY</span>{" c.id, c.name"}</pre>
                  </div>
                  <div className={"tabPanel" + (heroTab === "sql-good" ? " active" : "")}>
                    <pre><span className="sc">{"-- ✓ Correct: each relationship aggregated\n-- independently in a subquery first."}</span>{"\n"}<span className="sk">SELECT</span>{" c.name,\n       o.order_count,\n       i.items_total,\n       s.shipping_total\n"}<span className="sk">FROM</span>{"   customer c\n"}<span className="sk">JOIN</span>{"  ("}<span className="sk">SELECT</span>{" customer_id, "}<span className="sk">COUNT</span>{"(*) order_count\n       "}<span className="sk">FROM</span>{" orders "}<span className="sk">GROUP BY</span>{" customer_id) o\n       "}<span className="sk">ON</span>{" o.customer_id = c.id\n"}<span className="sk">JOIN</span>{"  ("}<span className="sk">SELECT</span>{" o.customer_id,\n              "}<span className="sk">SUM</span>{"(i.price * i.quantity) items_total\n       "}<span className="sk">FROM</span>{" orders o\n       "}<span className="sk">JOIN</span>{" order_item i "}<span className="sk">ON</span>{" i.order_id = o.id\n       "}<span className="sk">GROUP BY</span>{" o.customer_id) i\n       "}<span className="sk">ON</span>{" i.customer_id = c.id\n"}<span className="sk">JOIN</span>{"  ("}<span className="sk">SELECT</span>{" o.customer_id,\n              "}<span className="sk">SUM</span>{"(s.cost) shipping_total\n       "}<span className="sk">FROM</span>{" orders o\n       "}<span className="sk">JOIN</span>{" shipment s "}<span className="sk">ON</span>{" s.order_id = o.id\n       "}<span className="sk">GROUP BY</span>{" o.customer_id) s\n       "}<span className="sk">ON</span>{" s.customer_id = c.id"}</pre>
                  </div>
                </div>
                <p className="prose heroNote">
                  NQL's relationship operator compiles each path to an independent correlated sub-scan.
                  The correct SQL requires explicit subqueries most people don't write by default.
                </p>
              </div>
            </div>
          </div>
        </div>

        <div className="rule" />

        {/* ── Problem ─────────────────────────────────────────────── */}
        <section id="problem" className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Motivation</span>
            <h2 className="sectionTitle">SQL wasn't built for this.</h2>
            <p className="lead">
              SQL was designed for flat, normalized tables in the 1970s. Your data — and your
              application code — has structure and nesting. The mismatch shows up everywhere.
            </p>
            <div className="grid-2 fadeUp">
              <div className="card">
                <div className="cardTitle" style={{ color: "var(--red)" }}>✕ Fan-out hazard</div>
                <p className="prose">
                  Join two independent tables onto the same parent and SQL silently creates a
                  cross-product. An order with 3 items and 2 shipments gives 6 rows — every SUM is
                  wrong. The fix (separate subqueries) is never what you write first.
                </p>
                <div style={{ marginTop: "1rem" }} className="codeBlock">
                  <pre><span className="sc">{"-- order with 3 items × 2 shipments = 6 rows"}</span>{"\n"}<span className="sk">JOIN</span>{" order_item i "}<span className="sk">ON</span>{" i.order_id = o.id\n"}<span className="sk">JOIN</span>{" shipment s   "}<span className="sk">ON</span>{" s.order_id = o.id\n"}<span className="sk">SUM</span>{"(i.price)  "}<span className="sc">{"-- inflated 2×"}</span>{"\n"}<span className="sk">SUM</span>{"(s.cost)   "}<span className="sc">{"-- inflated 3×"}</span></pre>
                </div>
              </div>
              <div className="card">
                <div className="cardTitle" style={{ color: "var(--red)" }}>✕ Impedance mismatch</div>
                <p className="prose">
                  Your application code uses nested objects. SQL forces you to flatten everything
                  then reassemble it in code. ORMs patch the gap but don't close it — you still
                  fight N+1 queries, over-fetching, and hand-rolled mapping.
                </p>
                <p className="prose">
                  NQL output is nested. A query that fetches a customer with their orders returns
                  exactly that shape, ready to use.
                </p>
              </div>
              <div className="card">
                <div className="cardTitle" style={{ color: "var(--red)" }}>✕ Invisible scope</div>
                <p className="prose">
                  SQL subqueries can silently reach columns from any outer level. Queries are fragile
                  to refactoring and hard to reason about in isolation. There's no clear rule for
                  what a name can resolve to.
                </p>
                <p className="prose">
                  In NQL, scope is bounded by projection boundaries. The complete rule fits in one sentence.
                </p>
              </div>
              <div className="card">
                <div className="cardTitle" style={{ color: "var(--red)" }}>✕ Type system gaps</div>
                <p className="prose">
                  SQL doesn't model nullability uniformly, can't express nested structure in the type,
                  and has no distinction between ordered and unordered results. Errors appear at runtime.
                </p>
                <p className="prose">
                  NQL types are structural, nullability is explicit everywhere, and{" "}
                  <code>ordered_table</code> vs <code>table</code> statically gates what operations are valid.
                </p>
              </div>
            </div>
          </div>
        </section>

        <div className="rule" />

        {/* ── Language Tour ───────────────────────────────────────── */}
        <section id="language" className="section">
          <div className="wrap">
            <span className="eyebrow">Language Tour</span>
            <h2 className="sectionTitle">A small core that composes.</h2>
            <p className="lead">
              Every operation has a precise input/output type. They chain naturally. Complexity
              comes from composition, not from memorising special cases.
            </p>

            {/* Structs */}
            <div
              className="grid-2 fadeUp"
              style={{ paddingBottom: "2.5rem", borderBottom: "1px solid var(--line)", marginBottom: "2.5rem" }}
            >
              <div>
                <h3 className="cardTitle" style={{ fontSize: "1.05rem", marginBottom: "0.6rem" }}>
                  Structs are first-class values
                </h3>
                <p className="prose">
                  A struct literal like <code>{"{"}"name": "Alice", "age": 42{"}"}</code> is a value, not a row.
                  Fields can reference earlier siblings by name — scope grows left-to-right,
                  deterministically. Nesting is unlimited.
                </p>
                <p className="prose">
                  The type annotator resolves every name before execution. A forward reference is
                  a compile error, not a runtime surprise.
                </p>
                <div className="callout">
                  <p className="prose">
                    Each field is in scope for fields that come after it — ordered, deterministic, no surprises.
                  </p>
                </div>
              </div>
              <div className="codeBlock">
                <pre><span className="sc">{"-- simple struct"}</span>{"\n"}<span className="sf">{"{"}</span><span className="sf">name</span>{": "}<span className="ss">{"\"Alice\""}</span>{", "}<span className="sf">age</span>{": "}<span className="sn">42</span>{"}\n\n"}<span className="sc">{"-- sibling reference"}</span>{"\n"}{"{"}<span className="sf">x</span>{": "}<span className="sn">1</span>{", "}<span className="sf">y</span>{": "}<span className="sn">2</span>{", "}<span className="sf">sum</span>{": x + y}\n\n"}<span className="sc">{"-- nested"}</span>{"\n"}{"{"}<span className="sf">point</span>{": {"}<span className="sf">x</span>{": "}<span className="sn">3</span>{", "}<span className="sf">y</span>{": "}<span className="sn">4</span>{"}, "}<span className="sf">label</span>{": "}<span className="ss">{"\"origin\""}</span>{"}\n\n"}<span className="sc">{"-- forward reference → compile error"}</span>{"\n"}{"{"}<span className="sf">b</span>{": a + "}<span className="sn">1</span>{", "}<span className="sf">a</span>{": "}<span className="sn">1</span>{"}"}<span className="sc">{"  -- ✗"}</span></pre>
              </div>
            </div>

            {/* Projection */}
            <div
              className="grid-2 fadeUp"
              style={{ paddingBottom: "2.5rem", borderBottom: "1px solid var(--line)", marginBottom: "2.5rem" }}
            >
              <div className="codeBlock">
                <pre><span className="sc">{"-- select a field"}</span>{"\n"}{"{"}<span className="sf">x</span>{": "}<span className="sn">1</span>{", "}<span className="sf">y</span>{": "}<span className="sn">2</span>{"}{x}              "}<span className="sc">{"-- {x: 1}"}</span>{"\n\n"}<span className="sc">{"-- compute a new field"}</span>{"\n"}{"{"}<span className="sf">x</span>{": "}<span className="sn">2</span>{"}"}<span className="sf">{"{"}</span><span className="sf">z</span>{": x * "}<span className="sn">3</span>{"}"}<span className="sc">{"             -- {z: 6}"}</span>{"\n\n"}<span className="sc">{"-- wildcard skips already-seen"}</span>{"\n"}{"{"}<span className="sf">x</span>{": "}<span className="sn">1</span>{", "}<span className="sf">y</span>{": "}<span className="sn">2</span>{"}"}<span className="sf">{"{"}</span><span className="sf">x</span>{": "}<span className="sn">99</span>{", *}         "}<span className="sc">{"-- {x: 99, y: 2}"}</span>{"\n\n"}<span className="sc">{"-- output frame visible to later fields"}</span>{"\n"}{"{"}<span className="sf">x</span>{": "}<span className="sn">1</span>{"}"}<span className="sf">{"{"}</span><span className="sf">a</span>{": "}<span className="sn">2</span>{", "}<span className="sf">b</span>{": a * x}        "}<span className="sc">{"-- {a: 2, b: 2}"}</span>{"\n\n"}<span className="sc">{"-- chained (scope bounded per step)"}</span>{"\n"}{"{"}<span className="sf">x</span>{": "}<span className="sn">1</span>{", "}<span className="sf">y</span>{": "}<span className="sn">2</span>{"}"}<span className="sf">{"{"}</span><span className="sf">a</span>{": x+y}"}<span className="sf">{"{"}</span><span className="sf">b</span>{": a*"}<span className="sn">2</span>{"}"}<span className="sc">{"   -- {b: 6}"}</span></pre>
              </div>
              <div>
                <h3 className="cardTitle" style={{ fontSize: "1.05rem", marginBottom: "0.6rem" }}>
                  Projection as transformation
                </h3>
                <p className="prose">
                  The <code>{"{}"}</code> operator transforms any struct. Items can be a bare field name
                  (pass-through), a <code>name: expr</code> computed field, or <code>*</code> for all
                  fields not yet emitted.
                </p>
                <p className="prose">
                  Both the input frame and the growing output frame are in scope while computing
                  fields — so a later field can reference one you just defined.
                </p>
                <p className="prose">
                  Scope does not cross projection boundaries.{" "}
                  <code>{"{x:1}{a:x+1}{b:x}"}</code> is a compile error — <code>x</code>{" "}
                  isn't visible past the first projection.
                </p>
              </div>
            </div>

            {/* Types */}
            <div className="grid-2 fadeUp">
              <div>
                <h3 className="cardTitle" style={{ fontSize: "1.05rem", marginBottom: "0.6rem" }}>
                  Structural type system
                </h3>
                <p className="prose">
                  Every expression has a statically-known type. The annotator catches field-not-found
                  errors, type mismatches, and scope violations before any execution begins.
                </p>
                <p className="prose">
                  Nullability is explicit: <code>T</code> is non-nullable, <code>T?</code> is nullable.
                  Null propagates automatically. Resolution is deliberate: <code>.or(default)</code>,{" "}
                  <code>!</code> (assert non-null), or <code>.has_value()</code> to filter.
                </p>
              </div>
              <div style={{ border: "1px solid var(--line)", borderRadius: "var(--r)", overflow: "hidden" }}>
                <table className="typeTable">
                  <thead>
                    <tr><th>Type</th><th>Description</th></tr>
                  </thead>
                  <tbody>
                    <tr><td>int</td><td>Integer</td></tr>
                    <tr><td>float</td><td>Floating-point</td></tr>
                    <tr><td>text</td><td>String</td></tr>
                    <tr><td>bool</td><td>Boolean</td></tr>
                    <tr><td>timestamp</td><td>Date-time</td></tr>
                    <tr><td>struct(…)</td><td>Record with named typed fields</td></tr>
                    <tr><td>table(…)</td><td>Unordered multiset of structs</td></tr>
                    <tr><td>ordered_table(…)</td><td>Table with stable row order; gates operations like <code>.rank()</code></td></tr>
                    <tr><td>T?</td><td>Nullable; propagates automatically</td></tr>
                  </tbody>
                </table>
              </div>
            </div>
          </div>
        </section>

        <div className="rule" />

        {/* ── Features ────────────────────────────────────────────── */}
        <section id="features" className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Features</span>
            <h2 className="sectionTitle">Everything you need, nothing you don't.</h2>
            <p className="lead">A small set of operators with precise type contracts.</p>
            <div className="grid-3 fadeUp">
              {[
                { icon: "⛓", title: "Chained operations", desc: <>Filter <code>[]</code>, project <code>{"{}"}</code>, order <code>.order_by()</code>, slice <code>[:n]</code>. Each operator's output type determines what's valid next.</> },
                { icon: "🔗", title: "Relationships", desc: <>The <code>.rel{"{}"}</code> operator follows schema-defined relationships as independent correlated sub-scans. Fan-out is structurally impossible.</> },
                { icon: "◎", title: "Explicit nullability", desc: <>Non-nullable by default. <code>T?</code> propagates automatically. Resolving null is always a deliberate, visible choice.</> },
                { icon: "▦", title: "Group & flatten", desc: <><code>.group_by(key)</code> produces per-group nested tables. Aggregate inside, then <code>.flatten()</code> back. The window-function pattern, composably.</> },
                { icon: "↻", title: "Recursive traversal", desc: <><code>.recurse({"{"}"step{"}"})</code> walks a relationship repeatedly, always producing an <code>ordered_table</code>. Supports BFS/DFS, depth annotation, cycle detection.</> },
                { icon: "↕", title: "Running aggregates", desc: <><code>.prefix(field)</code> gives each row a nested table of all preceding values. Chain with any aggregate for running totals — no frame clause syntax.</> },
              ].map(({ icon, title, desc }) => (
                <div key={title} className="card">
                  <div className="featureIcon">{icon}</div>
                  <div className="cardTitle">{title}</div>
                  <p className="prose">{desc}</p>
                </div>
              ))}
            </div>
          </div>
        </section>

        <div className="rule" />

        {/* ── Internals ───────────────────────────────────────────── */}
        <section id="design" className="section">
          <div className="wrap">
            <span className="eyebrow">Internals</span>
            <h2 className="sectionTitle">Single-tier operator DAG.</h2>
            <p className="lead">
              NQL compiles to a Logical Query Plan — a flat DAG where every computation is a peer
              node. No two-tier operator/expression split.
            </p>
            <div className="fadeUp" style={{ display: "flex", flexDirection: "column", gap: "1rem", marginBottom: "2rem" }}>
              {[
                { n: 1, title: "One substrate", desc: "Scalars, struct constructors, and relational operators all live in the same DAG — one matcher, one substitution path for future optimization passes." },
                { n: 2, title: "Shared by construction", desc: "The LQP builder memoizes on AST identity. Two uses of the same expression produce one shared node — visible as two %N references in the SSA output." },
                { n: 3, title: "Access nodes at boundaries", desc: "Reading a field across an operator boundary goes through a FieldAccessNode. Within a body, sibling references are direct edges. Load-bearing for future column pruning." },
                { n: 4, title: "Type-driven dispatch", desc: "Behavior is decided by operand types at annotation time — no row-context markers, no global walk to determine where a computation runs." },
              ].map(({ n, title, desc }) => (
                <div key={n} className="principle">
                  <div className="principleNum">{n}</div>
                  <div>
                    <div className="cardTitle">{title}</div>
                    <p className="prose">{desc}</p>
                  </div>
                </div>
              ))}
            </div>
            <div className="codeBlock fadeUp">
              <pre>{`%0 = literal 1 : int
%1 = projection {a: %0} : {a: int}
%2 = field_access %1 "a" : int     `}<span className="sc">← shared: b: and c:'s left operand both ref %2</span>{`
%3 = literal 2 : int
%4 = binary_expr + %2 %3 : int
%5 = projection {b: %2, c: %4} : {b: int, c: int}`}</pre>
            </div>
            <p className="prose" style={{ marginTop: "0.65rem" }}>
              SSA output for <code>{"{a: 1}{b: a, c: b + 2}"}</code>. Toggle "Show query plan" in the
              playground below to see this for any expression.
            </p>
          </div>
        </section>

        <div className="rule" />

        {/* ── Playground ──────────────────────────────────────────── */}
        <section id="playground" className="section">
          <div className="wrap">
            <span className="eyebrow">Interactive</span>
            <h2 className="sectionTitle">Try NQL in your browser.</h2>
            <p className="lead">
              Type any NQL expression and run it against the live interpreter. The compiler runs
              entirely in your browser via WebAssembly — no server round-trip.
            </p>
            <Playground initialSchema={initialSchema} />
          </div>
        </section>

        <div className="rule" />

        {/* ── Roadmap ─────────────────────────────────────────────── */}
        <section id="roadmap" className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Status</span>
            <h2 className="sectionTitle">What's done, what's next.</h2>
            <p className="lead">
              The core expression engine — parsing, annotation, LQP compilation, and struct
              execution — is complete and tested. Table primitives are actively in progress.
            </p>
            <div className="roadmap fadeUp">
              {[
                { dot: "dotDone",   name: "Parser & AST",       desc: "Full grammar, source spans, error recovery",                       status: "statusDone",   label: "Done"        },
                { dot: "dotDone",   name: "Type annotator",     desc: "Struct types, scope frames, field resolution, binary ops",         status: "statusDone",   label: "Done"        },
                { dot: "dotDone",   name: "LQP builder",        desc: "Single-tier DAG, SSA serialization, memoized sharing",             status: "statusDone",   label: "Done"        },
                { dot: "dotDone",   name: "Executor",           desc: "Struct evaluation, catalog-backed scans, arithmetic",              status: "statusDone",   label: "Done"        },
                { dot: "dotActive", name: "Table primitives",   desc: "Scan, filter, project over tables; ordered_table type",            status: "statusActive", label: "In progress" },
                { dot: "dotSoon",   name: "Aggregates",         desc: "count, sum, avg, min, max; group_by",                              status: "statusSoon",   label: "Next"        },
                { dot: "dotSoon",   name: "Relationships",      desc: "Correlated sub-scans, to-one / to-many, named relationships",      status: "statusSoon",   label: "Next"        },
                { dot: "dotFuture", name: "Flatten & recurse",  desc: "Lateral unnest, graph traversal",                                  status: "statusFuture", label: "Planned"     },
                { dot: "dotFuture", name: "Nullability",        desc: "T?, propagation, .or(), !, .has_value()",                          status: "statusFuture", label: "Planned"     },
                { dot: "dotFuture", name: "Optimizer passes",   desc: "Constant folding, projection elimination, field-access shortcut",  status: "statusFuture", label: "Planned"     },
              ].map(({ dot, name, desc, status, label }) => (
                <div key={name} className="rmItem">
                  <div className={`dot ${dot}`} />
                  <div className="rmName">{name}</div>
                  <div className="rmDesc">{desc}</div>
                  <div className={`statusLabel ${status}`}>{label}</div>
                </div>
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
            <a href="#language">Docs</a>
            <a href="#playground">Playground</a>
          </div>
        </div>
      </footer>
    </div>
  );
}
