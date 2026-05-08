"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";

export default function LoginGate() {
  const router = useRouter();
  const [password, setPassword] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting || !password) return;
    setSubmitting(true);
    setErrorMessage(null);
    try {
      const response = await fetch("/api/auth", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ password }),
      });
      if (response.ok) {
        router.refresh();
        return;
      }
      if (response.status === 429) {
        setErrorMessage("Too many attempts. Try again later.");
      } else if (response.status === 401) {
        setErrorMessage("Wrong password.");
      } else {
        setErrorMessage(`Auth failed (HTTP ${response.status}).`);
      }
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "Auth failed.");
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="loginShell">
      <form className="loginCard" onSubmit={handleSubmit}>
        <div className="loginLogo">nql</div>
        <h1 className="loginTitle">Early preview</h1>
        <p className="loginText">This playground is invitation-only. Enter the access password to continue.</p>
        <input
          autoFocus
          type="password"
          value={password}
          onChange={(event) => setPassword(event.target.value)}
          placeholder="Password"
          className="loginInput"
          disabled={submitting}
          aria-label="Access password"
        />
        <button type="submit" className="loginBtn" disabled={submitting || !password}>
          {submitting ? "Signing in…" : "Enter"}
        </button>
        {errorMessage ? <p className="loginError">{errorMessage}</p> : null}
      </form>
    </div>
  );
}
