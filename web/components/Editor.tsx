"use client";

import { useMemo, useRef } from "react";

import CodeMirror, { Prec, keymap } from "@uiw/react-codemirror";

import { nql } from "@/lib/nqlLanguage";

interface Props {
  value: string;
  onChange: (value: string) => void;
  onRun: () => void;
}

export default function Editor({ value, onChange, onRun }: Props) {
  // CodeMirror's default keymap binds Mod-Enter to insertBlankLine and handles
  // the key before it bubbles to React, so the run shortcut must live in the
  // editor's own keymap at highest precedence.
  const onRunRef = useRef(onRun);
  onRunRef.current = onRun;
  const extensions = useMemo(
    () => [
      nql(),
      Prec.highest(
        keymap.of([{ key: "Mod-Enter", run: () => { onRunRef.current(); return true; } }]),
      ),
    ],
    [],
  );

  return (
    <CodeMirror
      value={value}
      onChange={onChange}
      extensions={extensions}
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
