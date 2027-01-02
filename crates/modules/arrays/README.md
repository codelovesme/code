# arrays — array utilities

Stateless native and browser implementations. No Config, callbacks or pending
work. Each answers `<Name>Result { value }`; errors are Exception with source
"arrays" and innerException null. A class the module does not have is refused before the program runs.

All handlers but Range require `value` to be an array. Missing required typed fields and wrong types
return Exception. An optional field takes its default when it is left out or
null: the two are the same.

| Handler | Other fields | Result value |
|---|---|---|
| Length | — | Number of elements |
| Contains | item (any, default null) | Bool |
| IndexOf | item (any, default null) | First zero-based index, or -1 |
| Reverse | — | Elements in reverse order |
| Slice | start? (default 0), end? (default length) | Elements in [start, end) |
| Unique | — | First occurrence of each distinct value, in source order |
| Sort | by? (string field name), descending? (Bool, default false) | Stable ascending/descending order |
| Range | from? (default 0), until, step? (default 1), and no `value` | The numbers from `from` up to but not including `until`, by `step` |
| Sum | — | Sequential sum; 0 for empty input |
| Min / Max | — | Smallest/largest number; null for empty input |

A missing item defaults to null, matching Code field access.
Contains, IndexOf and Unique use structural equality: arrays compare in order,
objects by field name rather than insertion order. Types are distinct (false
and 0 differ); signed zeros compare equal. Unique preserves the first matching
value. Native results retain its field order; browser results use the existing
JavaScript/JSON enumeration rules (integer-like object keys enumerate numerically). Unique compares each value
only with those that could equal it, so a long list takes time in proportion
to its length; what counts as equal is the same rule as everywhere.

Slice matches strings.Slice: start/end are finite safe integers (absolute value
<= 9007199254740991); negative positions count from the end, bounds clamp, and
end <= start gives []. For example, slicing [1, 2, 3] from -2 to -1 gives [2].

Sort accepts either finite numbers or strings, with one key type throughout.
With `by`, every item must be an object carrying that field; the key must have
one of those types. Missing, null, mixed, boolean or composite keys are errors,
not coerced or placed in an implicit ordering. Empty input returns [], after
validating options. An empty field name is valid. Strings sort by Unicode
scalar order, without locale or case folding (including astral characters,
where JavaScript's default UTF-16 ordering would differ). Descending reverses
key comparison only, so tied records retain their original order.

Range makes the list a counting loop walks:

```code
link "arrays" as arrays

send Range { until = 5 } to arrays get turns
loop i over turns.value              | 0, 1, 2, 3, 4
    if i = 2, continue               | nothing is counted by hand, to be skipped
```

A negative step counts down: `Range { from = 5, until = 0, step = -1 }` is
[5, 4, 3, 2, 1]. A range that is already past its end is []. All three are
whole numbers (absolute value <= 9007199254740991) and step is not 0. The whole
list is built in memory, 16 bytes a number, so a call makes at most 1,000,000
of them and answers an Exception past that; to count further, keep the counter
yourself:

```code
i = 0
loop
    if i = 5000000, break
    i += 1
```

Sum/Min/Max require finite numbers. Sum adds left to right, like math.Sum,
with no compensated summation; a non-finite final sum is an Exception. A
non-finite element or non-numeric element is always an Exception. Numeric zero
results normalize to +0. Empty Min/Max return null because there is no extremum.

Operations return new arrays without mutating the input. Code copy-on-write
semantics preserve nested input/result snapshots when a caller later updates
one.

Equality delegates to the runtime's (`code_values_equal`), on a machine and
in a page alike; no particle is serialized on the way. Number validation
rejects non-finite sort keys and numeric operands.

Length does not transport the container. The interpreter uses the optional
`code_module_dispatch_borrowed_v1` metadata view; compiled code reads the
array's ABI header. Array Length does not walk its elements.

Length now lives in arrays for lists and strings for text. Core Length is
gone; index-context length remains in the language.

In a browser the same Rust answers inside the page's wasm, over `code-native`
built `no_std` with the runtime's heap (2.38): there is no JavaScript half, and
a page is never asked, whoever hosts the program. A browser program built
before 2.38 asks its page for arrays and gets no answer from a 2.38 page, so
it is rebuilt with its host.
