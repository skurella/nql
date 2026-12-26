// Syntax highlighting for NQL — one tokenizer for the playground editor and
// for static code on the site.
//
// A token-level stream tokenizer, not a full parser: NQL's lexical structure
// is small (see python/nql/planner/grammar.lark) and a second grammar would
// have to be kept in sync with the Lark one. One token of look-ahead/behind
// is enough to tell calls, field definitions and field accesses apart.
//
// Beyond the implemented grammar it also recognises syntax the spec
// (docs/language/) uses in examples: `$parameters`. The target of a cast
// (`x::T`, `x::?T`: a name, a call such as `list(int)`, a trailing `?`) is
// coloured as a type.
//
// Every token renders as `<span class="nql-<token>">`, in the editor and in
// static code alike; the colours live in app/globals.css.

import {
  StreamLanguage,
  StringStream,
  syntaxHighlighting,
  type StreamParser,
} from "@codemirror/language";
import { Tag, tagHighlighter, tags } from "@lezer/highlight";

// Each token's tag derives from the closest standard tag, so generic
// CodeMirror themes would still colour it sensibly. (Lezer can't derive from
// modified tags like `function(variableName)`, so these are all base tags.)
// Token names must not be CodeMirror legacy names (`type`, `variable`,
// `property`, `def`, `error`, …): StreamLanguage resolves those itself and
// ignores the tokenTable entry.
const PARENT_TAGS = {
  comment: tags.lineComment,
  keyword: tags.keyword,
  bool: tags.bool,
  number: tags.number,
  string: tags.string,
  operator: tags.operator,
  call: tags.variableName,
  fieldDef: tags.propertyName,
  field: tags.propertyName,
  name: tags.variableName,
  param: tags.variableName,
  castType: tags.typeName,
  bracket: tags.bracket,
  punctuation: tags.punctuation,
  invalid: tags.invalid,
} satisfies Record<string, Tag>;

export type NqlToken = keyof typeof PARENT_TAGS;
const TOKENS = Object.keys(PARENT_TAGS) as NqlToken[];
const TOKEN_TAGS = Object.fromEntries(
  TOKENS.map((t) => [t, Tag.define(PARENT_TAGS[t])]),
) as Record<NqlToken, Tag>;

interface State {
  // The previous significant token was `.`, so an identifier is a field access.
  afterDot: boolean;
  // The previous significant token was `::` or `::?`, so an identifier is a type.
  afterCast: boolean;
  // The previous significant token was a cast target's name that a `(` follows:
  // `list` in `x::list(int)`.
  castCall: boolean;
  // How many `(` of a cast target are open (`x::list(list(int))`); the names
  // inside are types too.
  castDepth: number;
  // The previous significant token closed a cast target's last `(`, so a `?`
  // that follows is the target's: `x::list(int)?`.
  closedCast: boolean;
  // The previous significant token ends an operand, so `and`/`or` are
  // operators; anywhere else they are names (`{and}`, `{x: or + 1}`).
  afterOperand: boolean;
}

const KEYWORDS = new Set(["and", "or", "not"]);
const BOOLEANS = new Set(["true", "false"]);
// Lark's contextual lexer lets these be names wherever an operand may start
// (`x.and`, `{or: 1}`, `{and}`); `not`, `true` and `false` stay reserved.
const BINARY_KEYWORDS = new Set(["and", "or"]);
const OPERAND_ENDS = new Set<NqlToken>(["number", "string", "param", "castType", "name", "field", "bool"]);
// Lark's common.FLOAT: `1.5`, `1.`, `.5`, each with an optional exponent,
// or `1e5`. Matched before INT so `79.0` is one token.
const FLOAT = /^(\d+\.\d*|\.\d+)([eE][+-]?\d+)?|^\d+[eE][+-]?\d+/;
const IDENT = /^[a-zA-Z_][a-zA-Z0-9_]*/;

function token(stream: StringStream, state: State): NqlToken | null {
  if (stream.eatSpace()) return null;
  // Comments run to the end of the line and leave the dot/cast/operand
  // context intact, like whitespace.
  if (stream.match("--")) {
    stream.skipToEnd();
    return "comment";
  }
  const tok = significantToken(stream, state);
  // A closing bracket and the postfix `!` (`x!`) and `?` (`int?`) also end
  // an operand.
  state.afterOperand =
    OPERAND_ENDS.has(tok) ||
    (tok === "bracket" && /[)\]}]/.test(stream.current())) ||
    (tok === "operator" && /^[!?]$/.test(stream.current()));
  return tok;
}

function significantToken(stream: StringStream, state: State): NqlToken {
  const { afterDot, afterCast, castCall, closedCast, afterOperand } = state;
  state.afterDot = false;
  state.afterCast = false;
  state.castCall = false;
  state.closedCast = false;

  if (closedCast && stream.match(/^\?(?!\?)/)) return "castType";

  if (stream.match(FLOAT) || stream.match(/^\d+/)) return "number";
  if (stream.peek() === '"') {
    stream.next();
    let escaped = false;
    let ch: string | void;
    while ((ch = stream.next()) != null) {
      if (ch === '"' && !escaped) return "string";
      escaped = !escaped && ch === "\\";
    }
    return "string"; // unterminated: highlight to end of line
  }
  if (stream.eat("$")) {
    stream.match(IDENT);
    return "param";
  }
  if (stream.match(/^`(?:``|[^`])*`?/)) return afterDot ? "field" : stream.match(/^\s*:(?!:)/, false) ? "fieldDef" : "name";
  if (stream.match(IDENT)) {
    if ((afterCast || state.castDepth > 0) && !afterDot) {
      stream.match(/^\?(?!\?)/);
      state.castCall = stream.match(/^\s*\(/, false) !== null;
      return "castType";
    }
    const word = stream.current();
    const isKeyword = BINARY_KEYWORDS.has(word) ? afterOperand : KEYWORDS.has(word);
    const reserved = isKeyword || BOOLEANS.has(word);
    // `not(a)` / `a and(b)` are operators, not calls; after `.` any word is a
    // field (`x.and`); a call after `.` is still coloured as a call.
    if (stream.match(/^\s*\(/, false) && (afterDot || !reserved)) return "call";
    if (afterDot) return "field";
    // `name: expr` in a struct, or a named argument (`by: …`).
    const isFieldDef = stream.match(/^\s*:(?!:)/, false);
    if (isFieldDef && !reserved) return "fieldDef";
    if (isKeyword) return "keyword";
    if (BOOLEANS.has(word)) return "bool";
    return "name";
  }
  if (stream.match(/^::\??/)) {
    state.afterCast = true;
    return "operator";
  }
  if (stream.match(/^(\?\?|=>|!=|<=|>=|\/\/|[=<>+\-*/%|!?])/)) return "operator";
  if (stream.match(/^[{}()[\]]/)) {
    const bracket = stream.current();
    // The parentheses of a cast target: `(` opens it after `::` or a target's
    // call name, or inside it; `)` closes one.
    if (bracket === "(" && (afterCast || castCall || state.castDepth > 0)) state.castDepth++;
    if (bracket === ")" && state.castDepth > 0) {
      state.castDepth--;
      state.closedCast = state.castDepth === 0;
    }
    return "bracket";
  }
  if (stream.eat(".")) {
    state.afterDot = true;
    return "punctuation";
  }
  if (stream.match(/^[,:]/)) return "punctuation";
  stream.next();
  return "invalid";
}

const startState = (): State => ({ afterDot: false, afterCast: false, castCall: false, castDepth: 0, closedCast: false, afterOperand: false });

const nqlStreamParser: StreamParser<State> = {
  name: "nql",
  startState,
  copyState: (state) => ({ ...state }),
  token,
  languageData: { commentTokens: { line: "--" } },
  tokenTable: TOKEN_TAGS,
};

const nqlHighlighter = tagHighlighter(
  TOKENS.map((t) => ({ tag: TOKEN_TAGS[t], class: `nql-${t}` })),
);

/** CodeMirror extension: NQL language + highlighting with `nql-*` classes. */
export function nql() {
  return [StreamLanguage.define(nqlStreamParser), syntaxHighlighting(nqlHighlighter)];
}

export interface NqlSpan {
  text: string;
  /** `null` for whitespace and line breaks. */
  token: NqlToken | null;
}

/** Tokenize NQL source for static rendering; the spans concatenate back to `code`. */
export function tokenizeNql(code: string): NqlSpan[] {
  const spans: NqlSpan[] = [];
  const state = startState();
  code.split("\n").forEach((line, i) => {
    if (i > 0) spans.push({ text: "\n", token: null });
    const stream = new StringStream(line, 4, 2);
    while (!stream.eol()) {
      const tok = token(stream, state);
      spans.push({ text: stream.current(), token: tok });
      stream.start = stream.pos;
    }
  });
  return spans;
}
