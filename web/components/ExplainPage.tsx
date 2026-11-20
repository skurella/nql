import Explainer from "@/components/Explainer";
import Nav from "@/components/Nav";

export default function ExplainPage() {
  return (
    <div>
      <Nav />
      <main>
        <section className="section">
          <div className="wrap exWrap">
            <span className="eyebrow">How a query is built</span>
            <h2 className="sectionTitle">From query to plan, one step at a time.</h2>
            <p className="lead">
              One walk over the query resolves each name in the scope and builds the plan. Step
              through it: the query text being built, the frames of the scope, and the plan nodes
              built so far.
            </p>
            <Explainer />
          </div>
        </section>
      </main>
    </div>
  );
}
