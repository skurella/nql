"use client";

import { useEffect, useRef, useState } from "react";

import { FEEDBACK_LIMIT } from "@/lib/feedback";
import { TURNSTILE_SCRIPT_URL } from "@/lib/turnstile";

interface Props {
  siteKey: string;
  /** Sends the feedback; answers an error message, or null once stored. */
  onSubmit: (feedback: string, honeypot: string, token: string) => Promise<string | null>;
  disabled: boolean;
}

/** The part of Turnstile's browser API the form uses. */
interface TurnstileApi {
  render(
    container: HTMLElement,
    options: {
      sitekey: string;
      appearance: "interaction-only";
      callback: (token: string) => void;
      "expired-callback": () => void;
      "error-callback": () => void;
    },
  ): string;
  reset(widgetId: string): void;
  remove(widgetId: string): void;
}

declare global {
  interface Window {
    turnstile?: TurnstileApi;
  }
}

let turnstileScript: Promise<TurnstileApi> | null = null;

// Turnstile's script loads the first time someone starts on feedback, so
// visitors who never give any do not load it.
function loadTurnstile(): Promise<TurnstileApi> {
  if (!turnstileScript) {
    turnstileScript = new Promise<TurnstileApi>((resolve, reject) => {
      const script = document.createElement("script");
      script.src = TURNSTILE_SCRIPT_URL;
      script.async = true;
      script.onload = () => {
        if (window.turnstile) resolve(window.turnstile);
        else reject(new Error("Turnstile did not load"));
      };
      script.onerror = () => reject(new Error("Turnstile did not load"));
      document.head.appendChild(script);
    }).catch((error: unknown) => {
      turnstileScript = null;
      throw error;
    });
  }
  return turnstileScript;
}

export default function Feedback({ siteKey, onSubmit, disabled }: Props) {
  const [text, setText] = useState("");
  // The honeypot field, which only bots fill in.
  const [honeypot, setHoneypot] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Turnstile's token for the next submission; null until the challenge passes.
  const [token, setToken] = useState<string | null>(null);
  const widgetContainer = useRef<HTMLDivElement>(null);
  const widget = useRef<{ api: TurnstileApi; id: string } | null>(null);
  const widgetRequested = useRef(false);
  // Whether the challenge has started, to say why Submit waits.
  const [verifying, setVerifying] = useState(false);
  // Set while a submission is in flight: a second Ctrl+Enter before the
  // re-render would send the same single-use token again.
  const submitInFlight = useRef(false);

  useEffect(() => () => {
    if (widget.current) widget.current.api.remove(widget.current.id);
  }, []);

  // Renders the challenge once, when someone starts on feedback.
  function startChallenge() {
    if (widgetRequested.current) return;
    widgetRequested.current = true;
    setVerifying(true);
    loadTurnstile()
      .then((api) => {
        if (!widgetContainer.current) return;
        const id = api.render(widgetContainer.current, {
          sitekey: siteKey,
          appearance: "interaction-only",
          callback: (newToken) => {
            setToken(newToken);
            setError(null);
          },
          "expired-callback": () => setToken(null),
          "error-callback": () => setError("Verification failed."),
        });
        widget.current = { api, id };
      })
      .catch((loadError: unknown) => {
        widgetRequested.current = false;
        setVerifying(false);
        setError(loadError instanceof Error ? loadError.message : String(loadError));
      });
  }

  const ready = Boolean(text.trim()) && token !== null;
  const waitingForToken = verifying && token === null;
  const submitLabel = submitting ? "Submitting…" : waitingForToken ? "Verifying…" : "Submit feedback";

  async function handleSubmit() {
    if (token === null) return;
    if (!text.trim()) return;
    if (submitInFlight.current) return;
    submitInFlight.current = true;
    setSubmitting(true);
    setError(null);
    const submitError = await onSubmit(text.trim(), honeypot, token);
    submitInFlight.current = false;
    setSubmitting(false);
    if (submitError === null) {
      setSubmitted(true);
      setText("");
      return;
    }
    setError(submitError);
    // A token passes once; the next attempt needs a new one.
    setToken(null);
    if (widget.current) widget.current.api.reset(widget.current.id);
  }

  return (
    <section className="pgFeedback">
      <label className="pgFeedbackLabel" htmlFor="feedback">Feedback</label>
      <textarea
        id="feedback"
        className="pgFeedbackText"
        value={text}
        maxLength={FEEDBACK_LIMIT}
        onFocus={startChallenge}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
            event.preventDefault();
            event.stopPropagation();
            void handleSubmit();
          }
        }}
        disabled={disabled || submitting || submitted}
        placeholder="What worked? What did not? Any questions about the language?"
      />
      <input
        className="pgFeedbackHoneypot"
        name="honeypot"
        type="text"
        tabIndex={-1}
        autoComplete="off"
        aria-hidden="true"
        value={honeypot}
        onChange={(event) => setHoneypot(event.target.value)}
      />
      <div ref={widgetContainer} />
      <div className="pgFeedbackActions">
        <button
          className="pgFeedbackBtn"
          onClick={() => void handleSubmit()}
          disabled={disabled || submitting || submitted || !ready}
        >
          {submitLabel}
        </button>
        {submitted ? <span className="pgThanks">Thanks.</span> : null}
        {error !== null ? <span className="pgFeedbackError">{error}</span> : null}
      </div>
    </section>
  );
}
