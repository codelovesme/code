# The Code reference

What the language does, a file for each part. The site shows the same files as
[pages](https://code.codeloves.me/docs.html#language-reference), and
the tests run every example in them, interpreted and built
(`tests/reference.rs`). They describe the source they are kept with, which can
be ahead of the newest release.

**Start here**

- [Installing Code](install.md): one line, a first program, and the other platforms.
- [Why Code](why.md): what is different, what it costs, and the questions people ask.
- [Coming from another language](from-another-language.md): a function, an `else`, a `while` or a `try`, and what to write instead.
- [Versions](versions.md): the two numbers, what will not change under you, and moving to a new release.
- [Testing and building in a pipeline](pipelines.md): an action for GitHub, and a container image for the rest.
- [The code command](command.md): run, build, test, format, the prompt and the debugger.

**The language**

- [Values](values.md): the six types, strings, equality, reading a part and setting one.
- [Names and scope](names.md): what `name = value` does, and where a name is seen.
- [Operators](operators.md): what each does, in which order, and how to type the symbols.
- [Conditions, loops and assert](control-flow.md): `if`, `loop`, `assert` and the layout of a block.
- [Particles, send and emit](particles.md): a value with a class, asking for something with it, and telling that something happened.
- [Types](types.md): labels, types of your own, and what the check refuses.
- [Handlers](handlers.md): what answers a particle, recursion, and `Trace`.
- [Errors](errors.md): a failure is an answer, and what still ends a program.
- [What the language deliberately does not have](left-out.md): the absences, with their reasons.

**Modules**

- [Modules](modules.md): linking a file or a library, and the published ones.
- [Linking while the program runs](hosting.md): a program that holds others.
- [Writing a module](writing-modules.md): what a module owes its program, and how to publish one.

**Underneath**

- [The two output modes](output-modes.md): interpreted and built, held to the same behaviour.
