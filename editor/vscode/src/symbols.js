// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
// The characters of the language a keyboard may not have, put in as they are
// typed. `src/symbols.rs` has the same list, for `code format`, and a test
// there holds the two together. The playground loads this very file.

export const SYMBOLS = [
    ["!=", "≠"],
    ["<=", "≤"],
    [">=", "≥"],
    ["==", "="],
    ["...", "…"],
    ["\\in", "∈"],
    ["\\notin", "∉"],
    ["\\union", "∪"],
];

/**
 * What the end of `line`, the text of a line up to the cursor, is typed for:
 * `{ typed, symbol }`, or null. Nothing in a text or a comment is.
 *
 * @param {string} line
 * @returns {{ typed: string, symbol: string } | null}
 */
export function symbolAt(line) {
    const found = SYMBOLS.find(([typed]) => line.endsWith(typed));
    if (found === undefined) return null;
    let text = false;
    for (let i = 0; i < line.length; i++) {
        if (text && line[i] === "\\") i++;
        else if (line[i] === '"') text = !text;
        else if (!text && line[i] === "|") return null;
    }
    return text ? null : { typed: found[0], symbol: found[1] };
}
