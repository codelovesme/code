# Why Code

For someone who already knows a language: what is different here, what each
difference costs, and the questions people arrive with.

## What is different

### Everything is a message

```code
Greet { name } =>
    return Greeting { text = "Hello, $name" }

emit Greet { name = "Ada" } to this get answer
assert answer = Greeting { text = "Hello, Ada" }
```

`emit` sends plain data and gets plain data back. That line stays the same
whether the answer comes from this file, a module written in Code, one written
in Rust, or a program in a browser page.

*Elsewhere* a function, a callback, an event listener and a remote call are four
things to learn. Here they are one.

*The cost:* a small helper takes more lines, and calls do not nest inside an
expression.

### Values are yours

```code
draft = { title = "Plan", tags = ["new"] }
sent = draft
draft.tags += "edited"
assert sent.tags = ["new"]
assert draft.tags = ["new", "edited"]
```

Changing a value changes the variable you name and nothing else.

*In JavaScript or Python* both names hold the same object, and `sent` has
changed too.

*The cost:* two places cannot watch one value. Whoever needs to know about a
change is sent a message.

### A failure is a value

```code
Share { total, people } =>
    return Each { value = total / people }

emit Share { total = 10, people = 0 } to this get each
assert each is Exception
assert each.message = "division by zero"
```

An error ends the handler it happened in and comes back as its answer. A module
cannot end your program.

*Elsewhere* it is thrown past every caller until one catches it.

*The cost:* nothing makes you look, and the program goes on. An answer nobody
took is said in one line when it is a failure; one that you took and did not
check stays quiet. At the top of a program, outside every handler, an error does
end it.

### One program, the same behaviour three ways

```code
third = 1 / 3
assert "$third" = "0.3333333333333333"
assert "naïve"[2] = "ï"
```

The interpreter, a native program and WebAssembly give the same answers, down to
the text of an error. Every test of the language runs both interpreted and
built.

*Elsewhere* a browser version is usually a second program, or a second language.

*The cost:* what one of the three cannot do is not in the language. It is a
module, which may be there for only some of them.

### A program can watch itself

```code
link "console.so" as term

Trace { steps, … } =>
    loop step over steps
        emit Print { value = "$step.id, inside $step.parent: $step.class" } to term

Boil {} =>
    return Water { hot = true }

Tea {} =>
    emit Boil to this get water
    return Cup { water = water }

emit Tea to this
```

```text
0, inside null: Tea
1, inside 0: Boil
```

Define `Trace`, and each interaction arrives as a tree of steps with their
times. There is nothing to install and nothing to add to the handlers.

*Elsewhere* this is a library, and a change in every function worth watching.

*The cost:* a program that defines it does a little more work at every step. One
that does not carries none of it.

### One way to write each thing

```code
total = 0
loop price over [5, 20, 30]
    if price < 10, continue
    total += price
assert total = 50
```

One loop, one `if`, one kind of call. There is no `else`, no `while` and no `;`,
and the parser refuses a second spelling. `code format` gives every program the
same shape.

*Elsewhere* a team agrees on this and keeps a tool to enforce it.

*The cost:* you will miss `else` for a week. Its replacement is sometimes a line
longer.

### Modules are instances behind a wall

```code counter.code
| counter.code
count = 0

Add {} =>
    count += 1
    return Count { value = count }
```

```code
link "counter"
link "arrays.so" as arrays

emit Add to this
emit Add to this get here
assert here.value = 2

emit Length { value = ["a", "b"] } to arrays get size
assert size.value = 2
```

Only handlers cross. What a file or a module keeps is its own, and nobody else
can read or change it. Link a native module twice under two names and there are
two of it, each with its own state.

*In JavaScript or Python* a module is one shared thing, and its variables can be
reached.

*The cost:* there is no reaching in. What the module's author did not make a
handler for, you cannot get at.

## Questions

### A handler looks like a function. Why is it not one?

It takes one thing and answers with one thing, and both are plain data. So any
call can be recorded, traced, replayed, or carried to another module or process
unchanged. And the sender does not need to know who answers.

A handler cannot be held as a value either, so no hidden state travels behind a
name.

### How do I write a small helper?

As a handler: three lines instead of one. If it is used in one place, writing it
there is often shorter.

### What about `map`, `filter` and callbacks?

There is one loop, and a list grows with `+=`: see
[Coming from another language](from-another-language.md#adding-up-map-and-filter).
A callback becomes a handler that a module sends a particle to.

### How do I write a condition with many ways, without `else`?

As a handler of `if …, return …` lines, where the first that fits answers:
[an example](from-another-language.md#if-and-else).

### Are there classes, objects or inheritance?

No. A particle has a class, which is its name, and handlers answer by that name.
Something that keeps state is a file or a module with handlers. There is no
inheritance.

### How do I do async? Are there threads?

There is no `async`, no `await`, no thread and no lock in the language. One
handler runs at a time.

Waiting is a module's job. It waits on a thread of its own, for a timer, a
socket or a key, and sends the program a particle when it has something:

```code
link "timer.so" as clock

Tick { left } =>
    if left = 0, return Finished {}
    emit Delay { ms = 10, then = Tick { left = left - 1 } } to clock
    return Waiting {}

emit Tick { left = 3 } to this
```

The program stays up while a module still has something to say, so nobody writes
a loop to keep it alive.

*The cost:* a handler that runs long holds everything else up, and one program
does not compute on two cores. A module that sends faster than the program
answers loses its oldest particles after 256.

### Can there be a data race?

Not in the language. One handler runs at a time, and no value is shared for
writing.

### What happens when two requests reach a server at once?

They wait in line and are answered one after the other. Work that waits, such as
a request to another server, need not hold the line: `http_client` takes
`later = true` and sends the answer when it is there.

A server that needs several cores runs as several processes.

### How do I do something every minute?

The handler that did it asks `timer` for the next one, as `Tick` does above.

### With no `try`, how do I catch an error? What if I do not look?

`if answer is Exception`. If you do not take the answer at all, a failure is said
in one line. If you take it and do not look, nothing happens: a field you read
from it is null, and the program goes on. That is the price of errors as values,
and the thing to be careful about here.

### Does a misspelt field silently become null?

Often not. `code run` and `code build` check the program first, and refuse a
field that a value written in the program, or a labelled one, never has:

```code fails
type Point = { x ∈ Number, y ∈ Number }

Move { p ∈ Point } =>
    return Moved { value = p.z }
```

A field of something whose shape nobody wrote down, such as a parsed document,
reads as null. Give it a label where it enters.
[Types](types.md) has what is checked and what is not.

### Is there a type system? Is it static?

There are labels, and you choose where to put them. What can be known from the
labels and the values in the program is refused before it runs; the rest is
checked where a labelled value arrives. A program without labels is allowed and
gets fewer answers from the check.

### How fast is it?

Built, on five programs measured beside C: from about as fast to twice the time.
The interpreter is many times slower, and is for trying things out. The numbers,
the unfavourable ones included, are on
[the comparison page](https://codelovesme.github.io/code/compare.html).

### Is there a garbage collector? Are values copied all the time?

No, and no. Values are counted, and freed when the last name that holds them
goes. Two names share one value until one of them changes it; only then is the
part that changes copied. [How it works](https://codelovesme.github.io/code/memory.html).

### What about large whole numbers?

A Number is a 64-bit float, as in JavaScript: whole numbers are exact up to about
nine quadrillion. One written in more digits than that is refused, not rounded.
Keep a longer one, such as an account number, as text. There is no decimal type;
money is counted in cents.

### How do I read a file, make a request, talk to a database?

Each is a module: `fs`, `http_client`, `mongodb`, and more than fifty others in
[the catalogue](https://codelovesme.github.io/code/catalog.html). There is no
module for an SQL database yet.

### Can I use a C or Rust library I already have?

Yes, behind a module: a small Rust crate that answers particles by calling it.
[Writing a module](writing-modules.md).

### May I use it in a commercial product?

Yes, closed or open. What you write is yours, and Code may be inside it. You owe
one line of credit. [The license](../../LICENSE).

### One person develops it. What if the project stops?

Then there are no new releases. What you have keeps working, and the license you
have does not end: you may go on using it, changing it for yourself and building
with it. Weigh that before building a business on it.

### How do I type `≠`?

Type `!=`, and the editors and the playground write it for you:
[Typing the symbols](operators.md#typing-the-symbols).

### What will not change under me?

A program written for language 1.0 means the same on every 1.x. What the numbers
promise is in [Versions](versions.md).

## When not to use Code

- **Heavy computing on many cores.** One program runs one handler at a time.
- **Code built on passing functions around.** Handlers are not values, so there
  are no combinators, no decorators and no lazy streams.
- **Exact decimals or big integers** at the centre of the work.
- **A field that lives on its libraries**, such as machine learning, data
  science or games in 3D. There are some fifty modules here, not a hundred
  thousand packages.
- **An older Mac.** macOS packages are for Apple silicon only.
- **A team that needs to hire for it**, or to find every answer on a forum.
  Almost nobody knows Code yet.
