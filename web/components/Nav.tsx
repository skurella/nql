"use client";

import { useState } from "react";

import Link from "next/link";
import { usePathname } from "next/navigation";

const GH_ICON = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
    <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z" />
  </svg>
);

export default function Nav() {
  const [drawerOpen, setDrawerOpen] = useState(false);
  const pathname = usePathname();

  function closeDrawer() {
    setDrawerOpen(false);
  }

  function navLinkClass(href: string) {
    return "navLink" + (pathname === href ? " navLinkActive" : "");
  }

  return (
    <nav className="nav">
      <div className="navBar">
        <Link className="navLogo" href="/">nql</Link>
        <div className="navLinks">
          <a className={navLinkClass("/")} href="/#problem">Why NQL</a>
          <Link className={navLinkClass("/language")} href="/language">Language</Link>
          <Link className={navLinkClass("/playground")} href="/playground">Playground</Link>
          <a className={navLinkClass("/")} href="/#roadmap">Roadmap</a>
        </div>
        <div className="navSpacer" />
        <a
          className="navGh"
          href="https://github.com/skurella/nql"
          target="_blank"
          rel="noopener noreferrer"
        >
          {GH_ICON}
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
        <a href="/#problem" onClick={closeDrawer}>Why NQL</a>
        <Link href="/language" onClick={closeDrawer}>Language</Link>
        <Link href="/playground" onClick={closeDrawer}>Playground</Link>
        <a href="/#roadmap" onClick={closeDrawer}>Roadmap</a>
        <a href="https://github.com/skurella/nql" target="_blank" rel="noopener noreferrer">GitHub ↗</a>
      </div>
    </nav>
  );
}
