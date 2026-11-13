import { tokenizeNql } from "@/lib/nqlLanguage";

/** NQL source as highlighted spans — the same tokens and `nql-*` classes as the playground editor. */
export default function NqlCode({ code }: { code: string }) {
  return (
    <>
      {tokenizeNql(code).map((span, i) =>
        span.token ? <span key={i} className={`nql-${span.token}`}>{span.text}</span> : span.text,
      )}
    </>
  );
}
