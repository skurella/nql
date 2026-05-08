"use client";

import { useState } from "react";

interface Props {
  plan: string | null;
}

export default function PlanView({ plan }: Props) {
  const [open, setOpen] = useState(false);

  return (
    <div className="pgPlanFrame">
      <button className="pgPlanToggle" onClick={() => setOpen((v) => !v)}>
        {open ? "▲ Hide" : "▼ Show"} query plan
      </button>
      {open ? (
        <pre className="pgPlanPre">{plan ?? "Run a valid query to inspect its LQP."}</pre>
      ) : null}
    </div>
  );
}
