import Link from "next/link";

import FadeObserver from "@/components/FadeObserver";
import Nav from "@/components/Nav";
import NqlCode from "@/components/NqlCode";
import Playground from "@/components/Playground";
import Tabs from "@/components/Tabs";
import { PLAYGROUND_EXAMPLES, indentTail, snippet } from "@/lib/landingExamples";

function NqlHeroExample() {
  return (
    <pre>
      <NqlCode code={snippet("hero")} />
    </pre>
  );
}

function VisionCode1() {
  return (
    <pre>
      <NqlCode code={snippet("semanticModel")} />
    </pre>
  );
}

function VisionCode2() {
  return (
    <pre>
      <NqlCode code={snippet("semiStructured")} />
    </pre>
  );
}

function VisionCode3() {
  return (
    <pre>
      <NqlCode code={snippet("accessControl")} />
    </pre>
  );
}

function VisionCode4() {
  return (
    <div style={{ marginTop: "0.75rem" }}><Tabs tabs={[
      { label: "Coordinator", panel: (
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
          {"        nql!("}<NqlCode code={indentTail(snippet("coordinatorView"), "        ")} />{")\n"}
          {"    }\n"}
          {"}"}
        </pre>
      )},
      { label: "Worker", panel: (
        <pre>
          <span className="sc">{"// Worker requests its assigned tasks via NQL."}</span>{"\n"}
          <span className="sk">let</span>{" my_work = nql!(\n"}
          <NqlCode code={"    " + indentTail(snippet("workerRequest"), "    ")} />{"\n"}
          {");\n\n"}
          <span className="sk">let</span>{" batch = my_work.latest()."}<span className="sk">await</span>{"?;"}
        </pre>
      )},
    ]} /></div>
  );
}

function VisionCode5() {
  return (
    <pre>
      <span className="sc">{"// Rerenders automatically as underlying data changes."}</span>{"\n"}
      <span className="sk">function</span>{" CustomerOrders({ userId }) {\n"}
      {"  "}<span className="sk">const</span>{" { data } = useNqlQuery(nql`\n"}
      <NqlCode code={"    " + indentTail(snippet("liveView"), "    ")} />{"\n"}
      {"  `);\n"}
      {"  "}<span className="sk">return</span>{" data\n"}
      {"    ? data.orders.map(o => <OrderRow key={o.created} order={o} />)\n"}
      {"    : <Loading />;\n"}
      {"}"}
    </pre>
  );
}

export default function LandingPage({ turnstileSiteKey }: { turnstileSiteKey: string | null }) {
  return (
    <FadeObserver>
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
                  Scalars, structs, and arrays are first-class values that can be arbitrarily composed.
                </p>
                <div className="heroActions">
                  <a href="/language" className="btn btnPrimary">Language tour</a>
                  <a href="#playground" className="btn btnGhost">Try the playground</a>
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
                </div>
                <Tabs tabs={[
                  { label: "NQL", panel: <NqlHeroExample /> },
                  { label: "SQL (naive)", panel: (
                    <pre><span className="sc">{"-- ✗ Wrong: joins produce a cross-product.\n-- An order with 3 items × 2 shipments = 6 rows,\n-- so every SUM is silently inflated."}</span>{"\n"}<span className="sk">SELECT</span>{" c.name,\n       "}<span className="sk">COUNT</span>{"("}<span className="sk">DISTINCT</span>{" o.id)      "}<span className="sk">AS</span>{" order_count,\n       "}<span className="sk">SUM</span>{"(i.price * i.quantity) "}<span className="sk">AS</span>{" items_total,\n       "}<span className="sk">SUM</span>{"(s.cost)               "}<span className="sk">AS</span>{" shipping_total\n"}<span className="sk">FROM</span>{"   customer c\n"}<span className="sk">JOIN</span>{"   orders o     "}<span className="sk">ON</span>{" o.customer_id = c.id\n"}<span className="sk">JOIN</span>{"   order_item i "}<span className="sk">ON</span>{" i.order_id    = o.id\n"}<span className="sk">JOIN</span>{"   shipment s   "}<span className="sk">ON</span>{" s.order_id    = o.id\n"}<span className="sk">GROUP  BY</span>{" c.id, c.name"}</pre>
                  )},
                  { label: "SQL (correct)", panel: (
                    <pre><span className="sc">{"-- ✓ Correct: each relationship aggregated\n-- independently in a subquery first."}</span>{"\n"}<span className="sk">SELECT</span>{" c.name,\n       o.order_count,\n       i.items_total,\n       s.shipping_total\n"}<span className="sk">FROM</span>{"   customer c\n"}<span className="sk">JOIN</span>{"  ("}<span className="sk">SELECT</span>{" customer_id, "}<span className="sk">COUNT</span>{"(*) order_count\n       "}<span className="sk">FROM</span>{" orders "}<span className="sk">GROUP BY</span>{" customer_id) o\n       "}<span className="sk">ON</span>{" o.customer_id = c.id\n"}<span className="sk">JOIN</span>{"  ("}<span className="sk">SELECT</span>{" o.customer_id,\n              "}<span className="sk">SUM</span>{"(i.price * i.quantity) items_total\n       "}<span className="sk">FROM</span>{" orders o\n       "}<span className="sk">JOIN</span>{" order_item i "}<span className="sk">ON</span>{" i.order_id = o.id\n       "}<span className="sk">GROUP BY</span>{" o.customer_id) i\n       "}<span className="sk">ON</span>{" i.customer_id = c.id\n"}<span className="sk">JOIN</span>{"  ("}<span className="sk">SELECT</span>{" o.customer_id,\n              "}<span className="sk">SUM</span>{"(s.cost) shipping_total\n       "}<span className="sk">FROM</span>{" orders o\n       "}<span className="sk">JOIN</span>{" shipment s "}<span className="sk">ON</span>{" s.order_id = o.id\n       "}<span className="sk">GROUP BY</span>{" o.customer_id) s\n       "}<span className="sk">ON</span>{" s.customer_id = c.id"}</pre>
                  )},
                ]} />
                <p className="prose heroNote">
                  First-class nesting support allows NQL to express semantic relationships in the data
                  model, leading to more natural queries.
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
                  <span className="statusLabel statusActive">In progress</span>
                </div>
                <p className="prose">
                  <code>nq</code> already <Link className="textLink" href="/docs/following">maintains
                  views incrementally</Link> over logs, Kafka topics and Postgres changes. Planned: a{" "}
                  <code>useNqlQuery</code>{" "}hook that subscribes a component to a live view&mdash;it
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

        {/* ── Playground ──────────────────────────────────────────── */}
        <section id="playground" className="section">
          <div className="wrap">
            <span className="eyebrow">Interactive</span>
            <h2 className="sectionTitle">Try NQL in your browser.</h2>
            <p className="lead">
              Type any NQL expression and run it against the live interpreter.
            </p>
            <Playground examples={PLAYGROUND_EXAMPLES} turnstileSiteKey={turnstileSiteKey} />
          </div>
        </section>

        <div className="rule" />

        {/* ── Command line ────────────────────────────────────────── */}
        <section id="nq" className="section">
          <div className="wrap" style={{ maxWidth: "44rem" }}>
            <span className="eyebrow">Command line</span>
            <h2 className="sectionTitle">The same queries on your own data.</h2>
            <p className="lead">
              <code>nq</code> runs NQL on JSON, CSV, Parquet, SQLite, Postgres and git repositories.
              The <Link className="textLink" href="/docs">docs</Link> start with how to build it, and
              the <Link className="textLink" href="/tutorials">tutorials</Link> walk through real tasks.
            </p>
            <div className="codeBlock">
              <pre className="wrapPre"><span className="sc">$ </span>nq <span className="nql-string">&apos;</span><NqlCode code="customers.{name, orders: count(orders)}" /><span className="nql-string">&apos;</span> shop.db</pre>
            </div>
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
                { n: 3, title: "Access nodes at boundaries", desc: "Reading a field across an operator boundary goes through a field access node. Within a struct, sibling references are direct edges." },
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
%1 = struct {a: %0} : {a: int}
`}<span className="sc">-- %2 is shared: b and c's left operand both reference it</span>{`
%2 = field_access %1 "a" : int
%3 = literal 2 : int
%4 = function + (%2, %3) : int
%5 = struct {b: %2, c: %4} : {b: int, c: int}
%6 = projection %5 over %1 depth 0 : {b: int, c: int}`}</pre>
            </div>
            <p className="prose" style={{ marginTop: "0.65rem" }}>
              SSA output for <code>{"{a: 1}.{b: a, c: b + 2}"}</code>. Toggle "Show query plan" in the
              playground above to see this for any expression.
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
                { dot: "dotDone",   name: "Table primitives",      desc: "Scan, filter, project, list literals; nested tables; cross-scope access",     status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Aggregates & grouping", desc: <><code>count</code>, <code>single</code>, <code>sum</code>, <code>avg</code>, <code>min</code>, <code>max</code>, <code>any</code>, <code>all</code>, <code>group</code>, <code>flatten</code></>,                                             status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Optional values",       desc: <><code>T?</code>, propagation, <code>??</code>, <code>!</code>, <code>has_value</code></>,                                     status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Explicit casts",        desc: <><code>x::T</code> and <code>x::?T</code> between numbers, text, booleans, dates and <code>dynamic</code> values</>,               status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Semi-structured data",  desc: <><code>dynamic</code> values: steps, casts to <code>struct</code> types, <code>entries</code></>,                                   status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Recursion",             desc: <><code>recurse</code> over trees and graphs</>,                                                                                      status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Ordering & slicing",    desc: <><code>sort</code>, indexing and slices, <code>distinct</code>, <code>union</code></>,                                              status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Text and time",         desc: "Functions on text, numbers, dates and timestamps",                                                                                    status: "statusDone",   label: "Done"    },
                { dot: "dotDone",   name: "Live results",          desc: <><code>nq</code> keeps a query&rsquo;s result current as its inputs change: <Link className="textLink" href="/docs/following">follow and views</Link></>,                    status: "statusDone",   label: "Done"    },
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
            <a href="/docs">Docs</a>
            <a href="/playground">Playground</a>
          </div>
        </div>
      </footer>
    </FadeObserver>
  );
}
