import type { RunResponse } from "@/lib/types";

interface Props {
  response: RunResponse | null;
  loading: boolean;
}

export default function Results({ response, loading }: Props) {
  if (loading) {
    return (
      <section className="panel">
        <div className="label">Result</div>
        <span className="emptyState">Running...</span>
      </section>
    );
  }

  if (!response) {
    return (
      <section className="panel">
        <div className="label">Result</div>
        <span className="emptyState">Run a query to see results.</span>
      </section>
    );
  }

  if (!response.ok) {
    const { kind, message, span } = response.error;
    return (
      <section className="panel">
        <div className="label">Error</div>
        <div className="errorBadge">{kind}</div>
        {span ? (
          <div className="spanNote">
            at position {span.start}-{span.end}
          </div>
        ) : null}
        <pre className="errorPre">{message}</pre>
      </section>
    );
  }

  return (
    <section className="panel">
      <div className="label">Result</div>
      <pre className="resultPre mono">{JSON.stringify(response.result, null, 2)}</pre>
    </section>
  );
}
