"use client";

import { useMemo, useRef, useSyncExternalStore } from "react";

import { oneDarkTheme } from "@codemirror/theme-one-dark";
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

  const dark = usePrefersDark();

  return (
    <CodeMirror
      value={value}
      onChange={onChange}
      extensions={extensions}
      // Only the editor follows the OS colour scheme for now; token colours
      // for dark mode are in globals.css. oneDarkTheme is the editor chrome
      // only (background, caret, selection, gutter), not its syntax colours.
      theme={dark ? oneDarkTheme : "light"}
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

const DARK_QUERY = "(prefers-color-scheme: dark)";

function usePrefersDark(): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const media = window.matchMedia(DARK_QUERY);
      media.addEventListener("change", onChange);
      return () => media.removeEventListener("change", onChange);
    },
    () => window.matchMedia(DARK_QUERY).matches,
    () => false,
  );
}
