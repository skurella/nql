"use client";

import { useEffect, useRef, useState } from "react";

import Nav from "@/components/Nav";
import Playground from "@/components/Playground";

const PLAYGROUND_EXAMPLES = [
  "42",
  "{x: 1, y: x + 2}",
  "customers.name",
  'customers[name="Alice"]{num_orders: count(orders)}',
];

function NqlHeroExample() {
  return (
    <pre>
      <span className="sf">customers</span>{"{\n"}
      {"  "}<span className="sf">name</span>{",\n"}
      {"  "}<span className="sf">order_count</span>{":    count("}<span className="sf">orders</span>{"),\n"}
      {"  "}<span className="sf">items_total</span>{":    sum("}<span className="sf">orders</span>{"."}<span className="sf">items</span>{"."}<span className="sf">price</span>{" * "}<span className="sf">orders</span>{"."}<span className="sf">items</span>{"."}<span className="sf">quantity</span>{"),\n"}
      {"  "}<span className="sf">shipping_total</span>{": sum("}<span className="sf">orders</span>{"."}<span className="sf">shipments</span>{"."}<span className="sf">cost</span>{")\n"}
      {"}"}
    </pre>
  );
}

function VisionCode1() {
  return (
    <pre>
      <span className="sf">customers</span>{"{\n"}
      {"  *,\n"}
      {"  "}<span className="sf">orders</span>{": "}<span className="sf">orders</span>{"["}<span className="sf">customer_id</span>{" = "}<span className="sf">id</span>{"]{\n"}
      {"    *,\n"}
      {"    "}<span className="sf">items</span>{": "}<span className="sf">order_items</span>{"["}<span className="sf">order_id</span>{" = "}<span className="sf">id</span>{"]\n"}
      {"  },\n"}
      {"  "}<span className="sf">lifetime_value</span>{": sum("}<span className="sf">orders</span>{"."}<span className="sf">items</span>{"."}<span className="sf">price</span>{" * "}<span className="sf">orders</span>{"."}<span className="sf">items</span>{"."}<span className="sf">quantity</span>{")\n"}
      {"}"}
    </pre>
  );
}

function VisionCode2() {
  return (
    <pre>
      <span className="sf">customers</span>{"["}<span className="sf">country</span>{" = "}<span className="ss">{"\"DE\""}</span>{"]{\n"}
      {"  "}<span className="sf">name</span>{",\n"}
      {"  "}<span className="sf">orders</span>{"["}<span className="sf">created</span>{"::date > "}<span className="ss">{"\"2024-01-01\""}</span>{"]{\n"}
      {"    "}<span className="sf">created</span>{"::date,\n"}
      {"    "}<span className="sf">status</span>{",\n"}
      {"    "}<span className="sf">total</span>{": sum("}<span className="sf">items</span>{"."}<span className="sf">price</span>{" * "}<span className="sf">items</span>{"."}<span className="sf">quantity</span>{")\n"}
      {"  }\n"}
      {"}"}
    </pre>
  );
}

function VisionCode3() {
  return (
    <pre>
      <span className="sc">{"-- View \"customer\": reads from customers, scoped to the requesting user."}</span>{"\n"}
      <span className="sf">customers</span>{"["}<span className="sf">$user</span>{".role = "}<span className="ss">{"\"admin\""}</span>{" "}<span className="sk">or</span>{" "}<span className="sf">id</span>{" = "}<span className="sf">$user</span>{".customer_id]{\n"}
      {"  "}<span className="sf">name</span>{",\n"}
      {"  "}<span className="sf">orders</span>{"["}<span className="sf">status</span>{" != "}<span className="ss">{"\"delivered\""}</span>{"]{created, status, total}\n"}
      {"}[=]\n\n"}
      <span className="sc">{"-- Frontend scope exposes only RBAC-protected views; no backend required."}</span>{"\n"}
      <span className="sf">customer</span>{"{"}<span className="sf">name</span>{", "}<span className="sf">orders</span>{"{"}<span className="sf">created</span>{", "}<span className="sf">status</span>{"}}"}
    </pre>
  );
}

function VisionCode4() {
  const [tab, setTab] = useState<"coordinator" | "worker">("coordinator");
  return (
    <div className="tabbedCode" style={{ marginTop: "0.75rem" }}>
      <div className="tabBar">
        <button className={"tabBtn" + (tab === "coordinator" ? " active" : "")} onClick={() => setTab("coordinator")}>Coordinator</button>
        <button className={"tabBtn" + (tab === "worker" ? " active" : "")} onClick={() => setTab("worker")}>Worker</button>
      </div>
      <div className={"tabPanel" + (tab === "coordinator" ? " active" : "")}>
        <pre>
          <span className="sc">{"#[derive(NqlSource)]"}</span>{"\n"}
          <span className="sk">struct</span>{" Coordinator {\n"}
          {"    tasks:   Vec<Task>,\n"}
          {"    workers: Vec<Worker>,\n"}
          {"}\n\n"}
          <span className="sk">impl</span>{" Coordinator {\n"}
          {"    "}<span className="sc">{"// View: tasks per worker, ordered by priority."}</span>{"\n"}
          {"    "}<span className="sc">{"#[nql_view]"}</span>{"\n"}
          {"    "}<span className="sk">fn</span>{" tasks_by_worker() {\n"}
          {"        nql!("}<span className="sf">workers</span>{"{*, "}<span className="sf">tasks</span>{": "}<span className="sf">tasks</span>{"["}<span className="sf">worker_id</span>{" = "}<span className="sf">id</span>{"]\n"}
          {"            .order_by("}<span className="sf">priority</span>{" "}<span className="sk">desc</span>{")})\n"}
          {"    }\n"}
          {"}"}
        </pre>
      </div>
      <div className={"tabPanel" + (tab === "worker" ? " active" : "")}>
        <pre>
          <span className="sc">{"// Worker requests its assigned tasks via NQL."}</span>{"\n"}
          <span className="sk">let</span>{" my_work = nql!(\n"}
          {"    "}<span className="sf">tasks_by_worker</span>{"["}<span className="sf">id</span>{" = "}<span className="sf">$self</span>{".id]\n"}
          {"        ."}<span className="sf">tasks</span>{"["}<span className="sf">status</span>{" = "}<span className="ss">{"\"pending\""}</span>{"][:10]\n"}
          {");\n\n"}
          <span className="sk">let</span>{" batch = my_work.latest()."}<span className="sk">await</span>{"?;"}
        </pre>
      </div>
    </div>
  );
}

function VisionCode5() {
  return (
    <pre>
      <span className="sc">{"// Rerenders automatically as underlying data changes."}</span>{"\n"}
      <span className="sk">function</span>{" CustomerOrders({ userId }) {\n"}
      {"  "}<span className="sk">const</span>{" { data } = useNqlQuery(nql`\n"}
      {"    "}<span className="sf">customers</span>{"["}<span className="sf">id</span>{" = "}<span className="sf">$userId</span>{"]{\n"}
      {"      "}<span className="sf">name</span>{",\n"}
      {"      "}<span className="sf">orders</span>{"["}<span className="sf">status</span>{" != "}<span className="ss">{"\"delivered\""}</span>{"]{created, status, total}\n"}
      {"    }.[=]\n"}
      {"  `);\n"}
      {"  "}<span className="sk">return</span>{" data\n"}
      {"    ? data.orders.map(o => <OrderRow key={o.created} order={o} />)\n"}
      {"    : <Loading />;\n"}
      {"}"}
    </pre>
  );
}

export default function LandingPage() {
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

  return (
    <div ref={fadeRootRef}>
      <Nav />

      <main>
        {/* ── Hero ────────────────────────────────────────────────── */}
        <div id="hero" className="hero">
          <div className="wrap">
            <div className="grid-2">
              <div className="fadeUp">
                <div style={{ marginBottom: "1rem" }}>
                  <span className={"badge badgeBlue"}>Research Preview</span>
                </div>
                <h1 className="heroTitle">
                  Query nested data<br />
                  <span className="accent">the way you think.</span>
                </h1>
                <p className="heroSub">
                  NQL is a typed query language built for structured and semi-structured data.
                  Scalars, structs, and arrays are first-class values that can be arbitrarily nested.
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
                  First-class nesting support allows NQL to access semantic relationships in the data
                  model. The projection operator compiles
                  each path to an independent correlated sub-scan. The correct SQL equivalent requires
                  writing out the IDs and explicit subqueries.
                </p>
              </div>
            </div>
          </div>
        </div>

        <div className="rule" />

        {/* ── Unification thesis ──────────────────────────────────── */}
        <section id="motivation" className="section">
          <div className="wrap">
            <span className="eyebrow">Motivation</span>
            <h2 className="sectionTitle">A handful of operations.<br />A dozen different languages.</h2>
            <p className="lead">
              Scalar operations, filtering, projections, grouping, aggregations, joins, nesting.
              Most of what any query language does reduces to some combination of these. SQL,
              GraphQL, jq, and Pandas each implement their subset&mdash;but each one is tied to a
              specific context, a specific data format, a specific runtime.
            </p>
            <p className="lead">
              NQL is a research prototype that takes this observation seriously: if the core
              operations are universal, the language expressing them should be too. A single
              expression should be executable against a relational database, a custom resolver, a
              JSON file, or an in-memory data structure.
            </p>
          </div>
        </section>

        <div className="rule" />

        {/* ── Vision ──────────────────────────────────────────────── */}
        <section id="vision" className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Vision</span>
            <h2 className="sectionTitle">One language, anywhere data lives.</h2>
            <p className="lead">
              The same NQL expression&mdash;same syntax, same type rules&mdash;running against a SQL
              database, a JSON file, a custom resolver, or an in-memory structure. The adapter
              changes; the query doesn't.
            </p>

            <div style={{ display: "flex", flexDirection: "column", gap: "2rem", marginTop: "2rem" }}>

              {/* ── 1. Nested view over flat tables ── */}
              <div className="card fadeUp">
                <div style={{ display: "flex", alignItems: "baseline", gap: "0.75rem", marginBottom: "0.5rem" }}>
                  <div className="cardTitle">Semantic model over relational tables</div>
                  <span className="statusLabel statusActive">In progress</span>
                </div>
                <p className="prose">
                  Foreign keys in relational databases serve as consistency checks and optimizer hints,
                  but do not enrich the data model. NQL lets you register the relationships once in
                  the schema and query them as nested structure&mdash;retrofitting a semantic model
                  onto a traditional relational database without changing the storage.
                </p>
                <div className="codeBlock" style={{ marginTop: "0.75rem" }}>
                  <VisionCode1 />
                </div>
              </div>

              {/* ── 2. JSON source with type casts ── */}
              <div className="card fadeUp">
                <div style={{ display: "flex", alignItems: "baseline", gap: "0.75rem", marginBottom: "0.5rem" }}>
                  <div className="cardTitle">Query semi-structured data</div>
                  <span className="statusLabel statusActive">In progress</span>
                </div>
                <p className="prose">
                  JSON columns in Postgres, VARIANT in Iceberg, or a raw JSON file&mdash;the same
                  query language applies. Type casts coerce semi-structured values to typed fields;
                  the rest of the query is unchanged.
                </p>
                <div className="codeBlock" style={{ marginTop: "0.75rem" }}>
                  <VisionCode2 />
                </div>
              </div>

              {/* ── 3. Access control + frontend ── */}
              <div className="card fadeUp">
                <div style={{ display: "flex", alignItems: "baseline", gap: "0.75rem", marginBottom: "0.5rem" }}>
                  <div className="cardTitle">Access control in the data layer</div>
                  <span className="statusLabel statusFuture">Planned</span>
                </div>
                <p className="prose">
                  A parameterized view encodes which records a user may see. The frontend sends an NQL
                  query directly to the database; no backend service in the critical path.
                </p>
                <div className="codeBlock" style={{ marginTop: "0.75rem" }}>
                  <VisionCode3 />
                </div>
              </div>

              {/* ── 4. In-memory data structure ── */}
              <div className="card fadeUp">
                <div style={{ display: "flex", alignItems: "baseline", gap: "0.75rem", marginBottom: "0.5rem" }}>
                  <div className="cardTitle">In-memory data as a queryable source</div>
                  <span className="statusLabel statusFuture">Planned</span>
                </div>
                <p className="prose">
                  Register any data structure as an NQL source. Views express the semantic model;
                  consumers query it with the same syntax used against a database or a JSON file&mdash;either locally or over a network.
                </p>
                <VisionCode4 />
              </div>

              {/* ── 5. Incremental view maintenance ── */}
              <div className="card fadeUp">
                <div style={{ display: "flex", alignItems: "baseline", gap: "0.75rem", marginBottom: "0.5rem" }}>
                  <div className="cardTitle">Live views over event streams</div>
                  <span className="statusLabel statusFuture">Planned</span>
                </div>
                <p className="prose">
                  NQL views can be maintained incrementally over a change stream. A{" "}
                  <code>useNqlQuery</code>{" "}hook subscribes a component to a live view&mdash;it
                  rerenders when the underlying data changes. No polling, no manual subscription
                  management.
                </p>
                <div className="codeBlock" style={{ marginTop: "0.75rem" }}>
                  <VisionCode5 />
                </div>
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
                  Fields can reference earlier siblings by name&mdash;scope grows left-to-right,
                  deterministically. Nesting is unlimited.
                </p>
                <p className="prose">
                  The type annotator resolves every name before execution. A forward reference is
                  a compile error, not a runtime surprise.
                </p>
                <div className="callout">
                  <p className="prose">
                    Each field is in scope for fields that come after it&mdash;ordered, deterministic, no surprises.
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
                  fields&mdash;so a later field can reference one you just defined.
                </p>
                <p className="prose">
                  Scope does not cross projection boundaries.{" "}
                  <code>{"{x:1}{a:x+1}{b:x}"}</code> is a compile error&mdash;<code>x</code>{" "}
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

        {/* ── Playground ──────────────────────────────────────────── */}
        <section id="playground" className="section">
          <div className="wrap">
            <span className="eyebrow">Interactive</span>
            <h2 className="sectionTitle">Try NQL in your browser.</h2>
            <p className="lead">
              Type any NQL expression and run it against the live interpreter. The compiler runs
              entirely in your browser via WebAssembly&mdash;no server round-trip.
            </p>
            <Playground examples={PLAYGROUND_EXAMPLES} />
          </div>
        </section>

        <div className="rule" />

        {/* ── Internals ───────────────────────────────────────────── */}
        <section id="design" className="section">
          <div className="wrap">
            <span className="eyebrow">Internals</span>
            <h2 className="sectionTitle">Single-tier operator graph.</h2>
            <p className="lead">
              NQL compiles to a Logical Query Plan&mdash;a flat graph where every computation is a peer
              node. No two-tier operator/expression split.
            </p>
            <div className="fadeUp" style={{ display: "flex", flexDirection: "column", gap: "1rem", marginBottom: "2rem" }}>
              {[
                { n: 1, title: "One substrate", desc: <>Scalars, struct constructors, and relational operators all live in the same graph&mdash;one matcher, one substitution path for future optimization passes.</> },
                { n: 2, title: "Shared by construction", desc: <>The LQP builder memoizes on AST identity. Two uses of the same expression produce one shared node&mdash;visible as two %N references in the SSA output.</> },
                { n: 3, title: "Access nodes at boundaries", desc: "Reading a field across an operator boundary goes through a field access node. Within a body, sibling references are direct edges." },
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
`}<span className="sc">-- %2 is shared: b and c's left operand both reference it</span>{`
%2 = field_access %1 "a" : int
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

        {/* ── Roadmap ─────────────────────────────────────────────── */}
        <section id="roadmap" className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Status</span>
            <h2 className="sectionTitle">What's done, what's next.</h2>
            <p className="lead">
              The proof-of-concept planner (parsing, annotation, LQP) and executor already support
              a significant subset of the language. The next work items are listed below.
            </p>
            <div className="roadmap fadeUp">
              {[
                { dot: "dotDone",   name: "Parser & AST",          desc: "Full grammar, source spans, error recovery",                   status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Type annotator",        desc: "Struct types, scope frames, field resolution, binary ops",     status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "LQP builder",           desc: "Single-tier operator graph, SSA serialization, memoized sharing",         status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Executor",              desc: "Struct evaluation, catalog-backed scans, arithmetic",          status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Table primitives",      desc: "Scan, filter, project; nested tables; cross-scope access",     status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Aggregates & grouping", desc: <><code>count</code>, <code>sum</code>, <code>avg</code>, <code>min</code>, <code>max</code>, <code>group_by</code></>,                                             status: "statusDone",   label: "Done"    },
                { dot: "dotSoon",   name: "Nullability",           desc: <><code>T?</code>, propagation, <code>.or()</code>, <code>!</code>, <code>.has_value()</code></>,                                     status: "statusSoon",   label: "Next"    },
                { dot: "dotSoon",   name: "Semi-structured data",  desc: <><code>dyn</code> type, type casting, lazy annotation</>,                                                                             status: "statusSoon",   label: "Next"    },
                { dot: "dotFuture", name: "Flatten & recurse",     desc: "Lateral unnest, graph traversal",                                                                                                     status: "statusFuture", label: "Planned" },
                { dot: "dotFuture", name: "Ordering & slicing",    desc: <><code>order_by</code>, slice notation <code>[:n]</code>, <code>ordered_table</code> type</>,                                        status: "statusFuture", label: "Planned" },
                { dot: "dotFuture", name: "Optimizer passes",      desc: "Constant folding, projection elimination, predicate pushdown",                                                                        status: "statusFuture", label: "Planned" },
                { dot: "dotFuture", name: "SQL backend",           desc: "Lower sections of the NQL LQP to SQL",                                                                                               status: "statusFuture", label: "Planned" },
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

        {/* ── Get Involved ─────────────────────────────────────────── */}
        <section id="get-involved" className="section">
          <div className="wrap" style={{ maxWidth: "44rem" }}>
            <span className="eyebrow">Get involved</span>
            <h2 className="sectionTitle">Early days&mdash;your input shapes the language.</h2>
            <p className="lead">
              NQL is a research prototype. The Python reference implementation interprets the
              language end-to-end; it is not production-ready and there is no deployment story yet.
            </p>
            <p className="lead">
              The goal of this preview is to find out whether the design resonates with people who
              have thought hard about the same problems: engineers working on distributed systems,
              full-stack web applications, or data.
            </p>
            <p className="lead">
              If any of this rings true, open an issue, start a discussion, or just read the
              code. Feedback on the language design and the type system is especially welcome.
            </p>
            <div style={{ display: "flex", gap: "0.75rem", marginTop: "2rem" }}>
              <a href="https://github.com/skurella/nql" target="_blank" rel="noopener noreferrer" className="btn btnPrimary">GitHub</a>
              <a href="/language" className="btn btnGhost">Language tour</a>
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
