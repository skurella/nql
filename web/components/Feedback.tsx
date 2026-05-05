"use client";

import { useState } from "react";

interface Props {
  onSubmit: (feedback: string) => Promise<void>;
  disabled: boolean;
}

export default function Feedback({ onSubmit, disabled }: Props) {
  const [text, setText] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  async function handleSubmit() {
    if (!text.trim()) {
      return;
    }

    setSubmitting(true);
    await onSubmit(text.trim());
    setSubmitting(false);
    setSubmitted(true);
    setText("");
  }

  return (
    <section className="feedback">
      <label className="label" htmlFor="feedback">
        Feedback
      </label>
      <textarea
        id="feedback"
        className="feedbackText"
        value={text}
        onChange={(event) => setText(event.target.value)}
        disabled={disabled || submitting || submitted}
        placeholder="What worked? What did not? Any questions about the language?"
      />
      <div className="feedbackActions">
        <button
          className="feedbackButton"
          onClick={() => void handleSubmit()}
          disabled={disabled || submitting || submitted || !text.trim()}
        >
          {submitting ? "Submitting..." : "Submit feedback"}
        </button>
        {submitted ? <span className="thanks">Thanks.</span> : null}
      </div>
    </section>
  );
}
