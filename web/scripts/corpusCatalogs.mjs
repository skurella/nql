/**
 * The catalogs of rust/corpus/corpus.json as the text the Rust compiler reads.
 * Not `JSON.stringify(JSON.parse(...))`: an int beyond 2^53 in a catalog
 * (the `casts` catalog's `big`) would lose its low digits in a JS number.
 */

/** The members of the JSON object whose text is `text` (starting at its `{`): key to the text of its value. */
export function rawMembers(text) {
  const members = new Map();
  let depth = 0;
  let key = null;
  let valueStart = -1;
  for (let at = 0; at < text.length; at++) {
    const c = text[at];
    if (c === '"') {
      const end = stringEnd(text, at);
      // A key is a string at depth 1 that is not a value (no pending key).
      if (depth === 1 && key === null) {
        key = JSON.parse(text.slice(at, end));
        valueStart = -1;
      } else if (depth === 1 && valueStart === -1) {
        valueStart = at;
      }
      at = end - 1;
    } else if (c === "{" || c === "[") {
      if (depth === 1 && valueStart === -1) valueStart = at;
      depth++;
    } else if (c === "}" || c === "]") {
      depth--;
      if (depth === 1 && key !== null) {
        members.set(key, text.slice(valueStart, at + 1));
        key = null;
      } else if (depth === 0 && key !== null) {
        // The object's last member, a string, number, true, false or null, ends here.
        members.set(key, text.slice(valueStart, at).trim());
      }
    } else if (depth === 1 && key !== null && valueStart === -1 && !" \n\r\t:,".includes(c)) {
      // A number, true, false or null.
      valueStart = at;
    } else if (depth === 1 && key !== null && valueStart !== -1 && c === ",") {
      members.set(key, text.slice(valueStart, at).trim());
      key = null;
    }
  }
  return members;
}

function stringEnd(text, start) {
  for (let at = start + 1; at < text.length; at++) {
    if (text[at] === "\\") at++;
    else if (text[at] === '"') return at + 1;
  }
  throw new Error("unterminated string");
}

/** The text of each catalog of `corpusText` (the text of corpus.json), by name. */
export function catalogTexts(corpusText) {
  const catalogs = rawMembers(corpusText).get("catalogs");
  return Object.fromEntries(rawMembers(catalogs));
}
