"use client";

import CodeMirror from "@uiw/react-codemirror";

interface Props {
  value: string;
  onChange: (value: string) => void;
}

export default function Editor({ value, onChange }: Props) {
  return (
    <CodeMirror
      value={value}
      onChange={onChange}
      basicSetup={{
        lineNumbers: true,
        foldGutter: false,
        dropCursor: false,
        allowMultipleSelections: false,
        indentOnInput: false,
      }}
      placeholder="customers"
      height="188px"
      style={{ fontSize: "0.82rem" }}
    />
  );
}
