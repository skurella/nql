import Footer from "@/components/Footer";
import Nav from "@/components/Nav";
import Playground from "@/components/Playground";

export default function PlaygroundPage({ turnstileSiteKey }: { turnstileSiteKey: string | null }) {
  return (
    <div>
      <Nav />
      <main>
        <section className="section">
          <div className="wrap">
            <span className="eyebrow">Interactive</span>
            <h2 className="sectionTitle">Try NQL in your browser.</h2>
            <p className="lead">
              Type any NQL expression and run it against the live interpreter.
            </p>
            <Playground linkable turnstileSiteKey={turnstileSiteKey} />
          </div>
        </section>
      </main>
      <Footer />
    </div>
  );
}
