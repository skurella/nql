"use client";

import { useEffect, useRef } from "react";

/** The side column, scrolled so that the current page is in view in a long list. */
export default function SideColumn({ children }: { children: React.ReactNode }) {
  const column = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const current = column.current?.querySelector<HTMLElement>('[aria-current="page"]');
    if (!column.current || !current) return;
    // Scroll the column only, never the window: a third of the way down.
    const below = current.getBoundingClientRect().top - column.current.getBoundingClientRect().top;
    column.current.scrollTop += below - column.current.clientHeight / 3;
  });

  return <div className="gdSide" ref={column}>{children}</div>;
}
