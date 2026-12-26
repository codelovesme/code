# What the language deliberately does not have

Each of these is a decision, not an omission waiting to be filled:

- **No functions.** Handlers, reached by `emit`, are the only call-like
  construct — and the only unit of reuse. They take a particle and return
  one; there are no parameters lists, no return-type declarations, and no
  way to hold one as a value.
- **No `else`.** Write a second `if`.
- **No `while`.** A bare `loop` with `break` is the unbounded loop.
- **No bare block.** A scope comes with a header — `if`, `loop`, or a
  handler. `{ }` is an object and never a scope, which is what makes every
  brace in a file mean one thing.
- **No shared mutation.** `fish.x = 1` changes the variable `fish`, never a
  value anything else holds: there are no references, so nothing can change
  under you.
- **No core I/O.** Reaching the outside world goes through a module, which
  keeps the runtime itself small and the dependency explicit in the source.
  Printing and standard input are `console`'s (`Print`, `ReadLine`,
  `ReadAll`), a program's arguments `env`'s (`Args`).

Everything currently known to be missing or imperfect is written up, one file
per task, in [`docs/todo/`](../../docs/todo).
