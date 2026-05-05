import type { SchemaEntry } from "@/lib/types";

interface Props {
  entries: SchemaEntry[];
  onExample: (query: string) => void;
}

export default function Schema({ entries, onExample }: Props) {
  return (
    <div className="schemaList">
      {entries.map((entry) => (
        <section key={entry.name}>
          <div className="schemaName mono">{entry.name}</div>
          <div className="schemaType">{entry.type}</div>
          <div className="exampleList">
            {entry.examples.map((example) => (
              <button
                className="exampleButton mono"
                key={example}
                onClick={() => onExample(example)}
                title="Load into editor"
              >
                {example}
              </button>
            ))}
          </div>
        </section>
      ))}
    </div>
  );
}
