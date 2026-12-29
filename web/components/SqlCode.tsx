// The SQL the tour shows: comments, strings, numbers and the keywords it uses.
const TOKEN =
  /(?<sc>--.*)|(?<string>'[^']*')|(?<number>\b\d+(?:\.\d+)?\b)|(?<sk>\b(?:SELECT|FROM|WHERE|GROUP BY|ORDER BY|LEFT JOIN|JOIN|ON|AS|VALUES)\b)/g;

const CLASS: Record<string, string> = { sc: "sc", sk: "sk", string: "nql-string", number: "nql-number" };

/** SQL source as highlighted spans, in the colours of the NQL beside it. */
export default function SqlCode({ code }: { code: string }) {
  const spans = [];
  let end = 0;
  for (const match of code.matchAll(TOKEN)) {
    const [kind] = Object.entries(match.groups!).find(([, text]) => text !== undefined)!;
    spans.push(code.slice(end, match.index));
    spans.push(<span key={match.index} className={CLASS[kind]}>{match[0]}</span>);
    end = match.index + match[0].length;
  }
  return <>{spans}{code.slice(end)}</>;
}
