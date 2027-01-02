# Why Code

**Code is a small language for programs made of parts that talk to each other.**
You write what a part does when a message reaches it. Then you run the file, or
build it, or open it in a browser, and it does the same in all three.

Why take it, when you already have a language?

- **Less to learn.** One loop, one `if`, and one way to ask for anything, be it
  your own file, a module or a web page.
- **Fewer ways to go wrong.** No value changes behind your back, no failure flies
  past you, no two threads race, and there is no memory to manage.
- **Quick to start and quick to run.** You run a file as you would in Python. It
  is compiled on the way, and from the second run on the loop we measured is next
  to C. [Every number](https://code.codeloves.me/compare.html), the bad ones too.
- **It tells you what it did.** Which part ran, what it answered and how long it
  took: for you, and for [your AI](https://code.codeloves.me/ai.html).

Below are the seven differences behind this. Each says what it is about, shows
it, and says what it costs. Then come the questions people arrive with, and
[when not to use Code](#when-not-to-use-code).

## Everything is a message

**One line calls anything.**

Parts of a program have to reach each other. Here they do it in one way: you send
a message, a small piece of data, and get one back. The example asks for a
greeting.

![Greet reaches this file, a Code module, a Rust module or a browser page.](images/why-message.svg)

```code
Greet { name ∈ String } =>
    return Greeting { text = "Hello, $name" }

send Greet { name = "Ada" } to this get answer
assert answer = Greeting { text = "Hello, Ada" }
```

`send` sends plain data and gets plain data back. That line stays the same
whether the answer comes from this file, a module written in Code, one written
in Rust, or a program in a browser page.

*Elsewhere* a function, a callback, an event listener and a remote call are four
things to learn. Here they are one.

*The cost:* a small helper takes more lines, and calls do not nest inside an
expression.

## Values are yours

**Nothing changes behind your back.**

Give a value to somebody else, or a second name, and it is still yours: what they
do to it does not reach you. In the example a plan has been sent, and is then
edited. What was sent stays as it was.

![Elsewhere two names hold one list. In Code each name has its own.](images/why-values.svg)

```code
draft = { title = "Plan", tags = ["new"] }
sent = draft
draft.tags += "edited"
assert sent.tags = ["new"]
assert draft.tags = ["new", "edited"]
```

*In JavaScript or Python* both names hold the same object, and `sent` has
changed too.

*The cost:* two places cannot watch one value. Whoever needs to know about a
change is sent a message.

## A failure is a value

**It comes back to the next line. You decide there.**

Things go wrong: a file is not there, a number is divided by zero. Here that is an
answer like any other, and the line under the question can look at it. The example
shares 10 between nobody, and goes on with 0.

![Elsewhere a failure flies past its callers. In Code it comes back to the next line.](images/why-failure.svg)

```code
Share { total ∈ Number, people ∈ Number } =>
    return Each { value = total / people }

send Share { total = 10, people = 0 } to this get each
if each ∈ Exception, each = Each { value = 0 }
assert each.value = 0
```

An error ends the handler it happened in and comes back as its answer. The line
under the `send` asks whether it did. If no line asks, the failure ends that
handler too and goes on to whoever called it. A module cannot end your program,
and a check before the run says where an answer is used as if it could not fail.

*Elsewhere* it is thrown past every caller until one catches it, and nothing in
the program shows where.

*The cost:* a failure that nobody takes, all the way up, is lost: the language
writes nothing by itself. A program that wants to know has one handler for it,
`Exception { message ∈ String, … } =>`. `code test` and the playground always
say it.

## One program, the same behaviour three ways

**Try it at once, build it native, open it in a browser.**

While you write, you want to run a file at once. When it is done, you want a fast
program, or a web page. Code has an interpreter, a compiler and WebAssembly for
that, and one file goes through all three. The example holds two things that
two versions of a program easily disagree on: a third as text, and a letter with
dots.

![Interpreted, built and in a browser, one third is the same number to the last digit.](images/why-same.svg)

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

## A program can watch itself

**It was slow. Which part?**

When a program is slow or wrong, you want to see inside. In Code you add one
handler, and the program tells it every step and how long that took. The example
makes tea, and finds out what the waiting was for.

![Elsewhere all you know is that Tea took 5 minutes. In Code you also see that Boil took 4 of them and Pour 1.](images/why-trace.svg)

```code times
link "console" as term

Trace { steps ∈ Array of Object, … } =>
    loop step over steps
        send Print { value = "$step.class took $step.ms ms" } to term
    return Shown {}

Boil {} =>
    heat = 15
    loop
        heat += 0.0001
        if heat > 100, break
    return Water { heat = heat }

Pour { water ∈ Any } =>
    return Cup { water = water }

Tea {} =>
    send Boil to this get water
    send Pour { water = water } to this get cup
    return cup

emit Tea
```

```text
Tea took 0.938 ms
Boil took 0.931 ms
Pour took 0.001 ms
```

That is one run: nearly all of the time went to `Boil`. Write a handler named
`Trace`, and the program tells you every step it took, which step it was inside
and how long it lasted. There is nothing to install, and `Tea`, `Boil` and
`Pour` stay as they are.

*Elsewhere* this is a library, and a change in every function worth watching.

*The cost:* a program that defines it does a little more work at every step. One
that does not carries none of it.

## One way to write each thing

**Read one program and you can read the next.**

Most languages let you write the same thing in five ways, so every team writes
another dialect. Code has one way for each. The example adds up prices and skips
the small ones, with the only loop and the only `if` there are.

![for, while, forEach, map, else and switch are crossed out. loop and if remain.](images/why-one-way.svg)

```code
total = 0
loop price over [5, 20, 30]
    if price < 10, continue
    total += price
assert total = 50
```

One loop, one `if`, one way to ask (`send`) and one to tell (`emit`). There is no `else`, no `while` and no `;`,
and the parser refuses a second spelling. `code format` gives every program the
same shape.

*Elsewhere* a team agrees on this and keeps a tool to enforce it.

*The cost:* you will miss `else` for a week. Its replacement is sometimes a line
longer.

## Modules are instances behind a wall

**Messages go through. Nothing else does.**

A program grows, and its parts begin to lean on each other's insides. Here they
cannot: a file is asked with a message, and what it keeps stays its own. The
example has a file that counts, and another that can only ask it to.

![A message enters the counter and an answer comes out. Reaching for its variable stops at the wall.](images/why-wall.svg)

```code counter.code
| counter.code
count = 0

Add {} =>
    count += 1
    return Count { value = count }
```

```code
link "counter" as counter
link "arrays" as arrays

send Add to counter
send Add to counter get here
assert here.value = 2

send Length { value = ["a", "b"] } to arrays get size
assert size.value = 2
```

Only handlers cross. What a file or a module keeps is its own, and nobody else
can read or change it. A program has one of each, whichever of its files link it,
so what is set up once is set up for all; `link new` opens another, with its own
state.

*In JavaScript or Python* a module is one shared thing too, but its variables can
be reached, and a second one is not to be had.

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
link "timer" as clock

Tick { left ∈ Number } =>
    if left = 0, return Finished {}
    emit Delay { ms = 10, then = Tick { left = left - 1 } } to clock
    return Waiting {}

emit Tick { left = 3 }
```

What can wait until the work at hand is done is an
[`emit`](particles.md#emit): the program goes on, and the event is heard after it.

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

With `if answer ∈ Exception` on the line under the `send`. If you do not look,
the failure ends the handler you are in and goes to the one that called it, up to
the program's own `Exception` handler. So the lines after a `send` run only when
it worked or when you asked.

### Does a misspelt field silently become null?

No. `code run` and `code build` check the program first, and refuse a field that a
value never has:

```code fails
type Point = { x ∈ Number, y ∈ Number }

Move { p ∈ Point } =>
    return Moved { value = p.z }
```

What came from outside, such as a parsed document, may be anything, and the check
has you ask what it is before you use it. A field that such a value turns out not
to have reads as null.
[Types](types.md) has what is checked and what is not.

### Is there a type system? Is it static?

Yes, and mostly. The type of a value is read from the program, through every
handler's answers. A handler's fields carry labels that say what it takes, and
what does not fit is refused before the run, or when it arrives if it came from
outside. A field without a label takes anything, and has to be asked about before
it is used.

### How fast is it?

Built, on five programs measured beside C: from about as fast to twice the time.
`code run` builds too, so that holds for a file you run. By the interpreter alone,
without building, the loop we measured takes many times longer, and is still about
three times as fast as Python. The numbers, the unfavourable ones included, are on
[the comparison page](https://code.codeloves.me/compare.html).

### Is there a garbage collector? Are values copied all the time?

No, and no. Values are counted, and freed when the last name that holds them
goes. Two names share one value until one of them changes it; only then is the
part that changes copied. [How it works](https://code.codeloves.me/memory.html).

### What about large whole numbers?

A Number is a 64-bit float, as in JavaScript: whole numbers are exact up to about
nine quadrillion. One written in more digits than that is refused, not rounded.
Keep a longer one, such as an account number, as text. There is no decimal type;
money is counted in cents.

### How do I read a file, make a request, talk to a database?

Each is a module: `fs`, `http_client`, `mongodb`, and more than fifty others in
[the catalogue](https://code.codeloves.me/catalog.html). There is no
module for an SQL database yet.

### Can I use a C or Rust library I already have?

Yes, behind a module: a small Rust crate that answers particles by calling it.
[Writing a module](writing-modules.md).

### May I use it in a commercial product?

Yes, closed or open. What you write is yours, and Code may be inside it. You owe
one line of credit. [The license](../../LICENSE).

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
