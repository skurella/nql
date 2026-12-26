/**
 * Build-time highlighting of the guide's fenced blocks, so no highlighter ships
 * to the browser. NQL uses the playground's tokenizer; the other languages get
 * a few regular expressions each, enough to set comments, strings, numbers,
 * keywords and keys apart. Tokens are `[text, class]`, the classes those of
 * app/globals.css, and their texts concatenate back to the code.
 */

import { tokenizeNql } from "../../lib/nqlLanguage.ts";

export function highlightNql(code) {
  return merge(tokenizeNql(code).map(({ text, token }) => [text, token === null ? null : `nql-${token}`]));
}

const COMMENT = "nql-comment";
const STRING = "nql-string";
const NUMBER = "nql-number";
const KEYWORD = "nql-keyword";
const CALL = "nql-call";
const KEY = "nql-fieldDef";
const TYPE = "nql-castType";
const PARAM = "nql-param";
const PUNCT = "nql-punctuation";

const words = (list, flags = "") => new RegExp(`\\b(?:${list.split(" ").join("|")})\\b`, flags);
const number = /\b\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?\b/;
const doubleQuoted = /"(?:\\.|[^"\\\n])*"/;
const singleQuoted = /'(?:\\.|[^'\\\n])*'/;

// Each language's rules in order of preference: at each position the first rule
// that matches wins. A regex is matched there (`y`); lookbehind sees the code.
const RULES = {
  rust: [
    [/\/\/[^\n]*|\/\*[\s\S]*?\*\//, COMMENT],
    [/b?r#*"[\s\S]*?"#*|b?"(?:\\.|[^"\\])*"|b?'(?:\\.|[^'\\\n])'/, STRING],
    [/#!?\[[^\]\n]*\]/, PARAM],
    [words("as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while true false"), KEYWORD],
    [/\b[A-Z]\w*|\b(?:bool|char|str|u8|u16|u32|u64|usize|i8|i16|i32|i64|isize|f32|f64)\b/, TYPE],
    [/\b[a-z_]\w*!?(?=\()|\b[a-z_]\w*!/, CALL],
    [number, NUMBER],
    [/[A-Za-z_]\w*/, null],
  ],
  yaml: [
    [/(?<=^|\s)#[^\n]*/, COMMENT],
    [/(?<=^[ \t]*(?:- )?)(?:"[^"\n]*"|'[^'\n]*'|[^\s:#'"-][^:#\n]*?)(?=:(?:\s|$))/, KEY],
    [doubleQuoted, STRING],
    [singleQuoted, STRING],
    [/\b(?:true|false|null)\b/, KEYWORD],
    [/(?<=[:\-[,][ \t]*)-?\d+(?:\.\d+)?(?=[ \t]*(?:$|[#,\]]))/, NUMBER],
    [/[\w./-]+/, null],
  ],
  json: [
    [/"(?:\\.|[^"\\\n])*"(?=\s*:)/, KEY],
    [doubleQuoted, STRING],
    [/-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b/, NUMBER],
    [/\b(?:true|false|null)\b/, KEYWORD],
    [/[{}[\]:,]/, PUNCT],
  ],
  sql: [
    [/--[^\n]*|\/\*[\s\S]*?\*\//, COMMENT],
    [/'(?:''|[^'])*'/, STRING],
    [words("select from where group by order having limit offset join left right inner outer full cross on as and or not in is null like between union all distinct insert into values update set delete create table view with case when then else end asc desc true false exists primary key references", "i"), KEYWORD],
    [/\b[A-Za-z_]\w*(?=\()/, CALL],
    [number, NUMBER],
    [/[A-Za-z_]\w*/, null],
  ],
  sh: [
    [/(?<=^|\s)#[^\n]*/, COMMENT],
    [/'[^']*'|"(?:\\.|[^"\\])*"/, STRING],
    [/\$\{?\w+\}?/, PARAM],
    [/(?<=^\s*|(?:\||&&|;|\$\()\s*)[A-Za-z_][\w.-]*(?=\s|$)/, CALL],
    [/(?<=^|\s)--?[A-Za-z][\w-]*/, KEY],
    [/[|&;<>]+|\\$/, PUNCT],
    [/[\w./-]+/, null],
  ],
};

export const LANGUAGES = ["nql", "text", ...Object.keys(RULES)];

export function highlight(lang, code) {
  if (lang === "nql") return highlightNql(code);
  const rules = (RULES[lang] ?? []).map(([pattern, name]) => [new RegExp(pattern.source, `my${pattern.flags}`), name]);
  const tokens = [];
  for (let at = 0; at < code.length; ) {
    let token = [code[at], null];
    for (const [pattern, name] of rules) {
      pattern.lastIndex = at;
      const match = pattern.exec(code);
      if (match && match[0].length > 0) {
        token = [match[0], name];
        break;
      }
    }
    tokens.push(token);
    at += token[0].length;
  }
  return merge(tokens);
}

/**
 * A shell command of a `console` block: as `sh`, with the query of an `nq`
 * call (its first quoted argument that no flag takes) highlighted as NQL.
 */
export function highlightCommand(command) {
  const tokens = highlight("sh", command);
  const result = [];
  let awaitingQuery = false;
  let previous = "";
  for (const [text, name] of tokens) {
    if (name === CALL) awaitingQuery = text === "nq";
    const quoted = name === STRING && text.length > 1;
    if (awaitingQuery && quoted && !previous.startsWith("-")) {
      awaitingQuery = false;
      result.push([text[0], STRING], ...highlightNql(text.slice(1, -1)), [text.at(-1), STRING]);
    } else {
      result.push([text, name]);
    }
    if (text.trim() !== "") previous = text;
  }
  return merge(result);
}

/** Joins neighbours of one class, to keep the generated module and the markup small. */
function merge(tokens) {
  const merged = [];
  for (const [text, name] of tokens) {
    const last = merged.at(-1);
    if (last && last[1] === name) last[0] += text;
    else if (text !== "") merged.push([text, name]);
  }
  return merged;
}
