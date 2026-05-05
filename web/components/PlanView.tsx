"use client";

import { useState } from "react";

interface Props {
  plan: string | null;
}

export default function PlanView({ plan }: Props) {
  const [open, setOpen] = useState(true);

  return (
    <section className="planFrame">
      <button className="planToggle" onClick={() => setOpen((current) => !current)}>
        {open ? "Hide" : "Show"} query plan
      </button>
      {open ? (
        <pre className="planPre mono">{plan ?? "Run a valid query to inspect its LQP."}</pre>
      ) : null}
    </section>
  );
}
