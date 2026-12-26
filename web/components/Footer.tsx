/** The footer of every page, with the commit the site runs. */
export default function Footer() {
  return (
    <footer className="footer">
      <div className="footerInner">
        <div className="footerSite">
          <div className="footerLogo">nql</div>
          <div className="footerCommit" data-testid="commit">{process.env.GIT_SHA ?? "dev"}</div>
        </div>
        <div className="footerLinks">
          <a href="https://github.com/skurella/nql" target="_blank" rel="noopener noreferrer">GitHub</a>
          <a href="/language">Language</a>
          <a href="/playground">Playground</a>
        </div>
      </div>
    </footer>
  );
}
