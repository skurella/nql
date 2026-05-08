import type { RunResponse } from "@/lib/types";

interface Props {
  response: RunResponse | null;
  loading: boolean;
}

export default function Results({ response, loading }: Props) {
  if (loading) {
    return (
      <div className="pgOutputWrap">
        <div className="pgOutputBar"><span>Result</span></div>
        <div className="pgOutputBody"><span className="pgEmptyState">Running…</span></div>
      </div>
    );
  }

  if (!response) {
    return (
      <div className="pgOutputWrap">
        <div className="pgOutputBar"><span>Result</span></div>
        <div className="pgOutputBody"><span className="pgEmptyState">Run a query to see results.</span></div>
      </div>
    );
  }

  if (!response.ok) {
    const { kind, message, span } = response.error;
    return (
      <div className="pgOutputWrap">
        <div className="pgOutputBar"><span>Error</span></div>
        <div className="pgOutputBody">
          <div className="pgErrorBadge">{kind}</div>
          {span ? (
            <div className="pgSpanNote">at position {span.start}–{span.end}</div>
          ) : null}
          <pre className="pgErrorPre">{message}</pre>
        </div>
      </div>
    );
  }

  return (
    <div className="pgOutputWrap">
      <div className="pgOutputBar"><span>Result</span></div>
      <div className="pgOutputBody">
        <pre className="pgResultPre">{JSON.stringify(response.result, null, 2)}</pre>
      </div>
    </div>
  );
}
