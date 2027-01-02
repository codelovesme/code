# `console` — a line out, and lines in

```code
link "console" as term

send Print { value = "Hello, Code!" } to term
```

The language has no print statement: the outside world is reached through a
module, and this is the one a first program links. On a machine the line goes
to standard output. In a page it goes to the browser's console. The program is
the same in both.

## The handlers

| Handler | Fields | Answers |
|---|---|---|
| `Print` | `value`: anything | `PrintResult { value }`: how many bytes the text took, without the line's end |
| `ReadLine` | none | `ReadLineResult { value, found }`: one line without its end, or `found = false` when there are no more |
| `ReadAll` | none | `ReadAllResult { value }`: everything left on standard input |

A String is printed as it is, and a Number, a Boolean or null in its own words.
A list or an object prints only its size, `[3 items]` or `{2 fields}`: put it in
a text, `"$value"`, to see all of it.

`ReadLine` and `ReadAll` are a machine's only. A page has no standard input,
and there an emit of one answers an `Exception`, as any class nobody handles.
