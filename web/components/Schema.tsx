import type { SchemaEntry } from "@/lib/types";

interface Props {
  entries: SchemaEntry[];
  activeExample: string;
  onExample: (query: string) => void;
}

export default function Schema({ entries, activeExample, onExample }: Props) {
  return (
    <div className="pgExampleList">
      {entries.map((entry) => (
        <div key={entry.name}>
          <div className="pgGroupLabel">{entry.name}</div>
          {entry.examples.map((example) => (
            <button
              className={"pgExampleBtn" + (activeExample === example ? " active" : "")}
              key={example}
              onClick={() => onExample(example)}
              title={example}
            >
              {example}
            </button>
          ))}
        </div>
      ))}
    </div>
  );
}
