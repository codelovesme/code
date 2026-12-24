# strings — text utilities

Stateless: the same handlers, inputs and results on a machine and in a browser.

| Handler | Inputs | Result value |
|---|---|---|
| Shout | value (string) | ASCII uppercase, followed by `!` |
| Echo | value (any, default null) | Unchanged value |
| Split | value (string), separator (nonempty string) | Array of substrings; empty parts survive |
| Join | value (array of strings), separator (string, may be empty) | Joined text |
| Trim | value (string) | Remove leading/trailing whitespace (Unicode's) |
| Upper / Lower | value (string) | Unicode case conversion |
| Length | value (string) | Unicode scalar count |
| Characters | value (string) | Array of the text's characters, in order |
| Contains / StartsWith / EndsWith | value, search (strings), ignore_case? (Bool, default false) | Bool |
| IndexOf | value, search (strings), ignore_case? (Bool, default false) | First zero-based scalar position, or -1 |
| Compare | value, other (strings), ignore_case? (Bool, default false) | -1 when value comes first, 1 when other does, 0 when they are the same |
| Replace | value, search, replacement (strings) | All literal, non-overlapping matches replaced |
| Slice | value (string), start? (default 0), end? (default length) | Text in [start, end) |
| Pad | value (string), width, fill? (default space), side? (default "left") | Text padded to width, never truncated |
| EncodeUri / DecodeUri | value (string) | The text as one part of an address (`a b/ç` is `a%20b%2F%C3%A7`), and back |

Each answers `<Name>Result { value }`. Unknown classes answer null; invalid
operands answer Exception with source "strings" and innerException null.
Missing required fields and wrong types are errors. Optional fields default
only when absent; explicit null is an error. Echo is the exception: it accepts
any value, including null.

Length, Characters, IndexOf, Slice and Pad count Unicode scalars, not UTF-8 bytes, UTF-16
units or visual graphemes: `a😀é` has length 3; `e` plus a combining accent
has length 2. Slice can separate a combining mark from its base character.

To walk a long text, loop over its Characters: `text[i]` finds its place from
the start of the text each time, so indexing every position of a long one
takes time in proportion to the square of its length.

Search is literal, with no regular expressions. Contains/StartsWith/EndsWith
match an empty search; IndexOf returns 0. `ignore_case` folds every letter to its lower case,
one character for one: `ABC` matches `bc`, `É` matches `é`, `İ` matches `i`. Replace is case-sensitive,
refuses an empty search and treats replacement text literally (including `$`).
For example, replacing `aa` with `b` in `aaa` gives `ba`.

Compare puts texts in the order of their Unicode scalars, which is the order
`arrays`' Sort gives a list of them: `apple` before `banana`, `Z` before `a`,
and `10` before `9`, since those are texts and `1` comes before `9`. Two
numbers that arrived as text are made numbers first (`json`'s Decode) and
then compared with `<`, which takes numbers only. `ignore_case` folds as it
does for Contains. There is no language's own alphabet in it.

Slice accepts finite safe integers (absolute value <= 9007199254740991).
Negative positions count from the end, bounds clamp to the string, and
end <= start returns empty text. Slice with start=1, end=2 of `a😀é` is `😀`.

Pad requires an integer width in 0..1000000. Fill is any nonempty string;
side is "left" or "right". Fill repeats and is cut at scalar boundaries:
padding `x` to width 4 with `ab` produces `abax` on the left or `xaba` on
the right. Validation also applies when the text already meets the width.
The width cap bounds newly padded output to at most 4 MB of UTF-8; existing
longer input is returned unchanged. No module state or Config is needed.

EncodeUri writes what JavaScript's `encodeURIComponent` does: letters, digits
and `-_.!~*'()` stay, every other character becomes `%XX` for each byte of its
UTF-8. DecodeUri reads that back, and refuses a `%` without two hex digits or
bytes that are not UTF-8. A `+` stays a plus.

Split supports multi-character separators. Adjacent/leading/trailing
separators retain empty parts, and splitting empty text returns [""]. Split
refuses an empty separator; Join accepts one, concatenating without a delimiter.
This extends the former single-character-only contract: previously rejected
multi-character separators now succeed, empty Join separators now succeed,
and empty Split reports "Split requires a non-empty 'separator' field".
Successful single-character behavior and other prior error messages remain.

Case conversion is Unicode's and not language-aware: `café` → `CAFÉ`,
`Straße` → `STRASSE` (so Upper can lengthen text), `İ` lowers to `i` plus a
combining dot, and `I` lowers to `i` in every language, Turkish included.
Trim removes Unicode whitespace, the no-break space among it.

Length now lives in strings for text and arrays for lists; core Length is
gone. Index-context length remains in the language.

In a browser the same Rust answers inside the page's wasm, over `code-native`
built `no_std` with the runtime's heap (2.38): there is no JavaScript half, and
a page is never asked, whoever hosts the program. A browser program built
before 2.38 asks its page for strings and gets no answer from a 2.38 page, so
it is rebuilt with its host.

The native interpreter can read Length's text through the optional borrowed
metadata API, without copying it into the module. Counting Unicode scalars
still scans the UTF-8 text; this is not constant-time string Length. Existing
interior-NUL transport limitations are retained, not a new string contract.
