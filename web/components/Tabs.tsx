"use client";

import { useState } from "react";

interface TabItem {
  label: string;
  panel: React.ReactNode;
}

export default function Tabs({ tabs }: { tabs: TabItem[] }) {
  const [active, setActive] = useState(0);
  return (
    <div className="tabbedCode">
      <div className="tabBar">
        {tabs.map((t, i) => (
          <button key={t.label} className={"tabBtn" + (active === i ? " active" : "")} onClick={() => setActive(i)}>
            {t.label}
          </button>
        ))}
      </div>
      {tabs.map((t, i) => (
        <div key={t.label} className={"tabPanel" + (active === i ? " active" : "")}>{t.panel}</div>
      ))}
    </div>
  );
}
