# `random` — numbers nobody can foresee

A die, a pick, a shuffled deck, a sky full of stars. And the same ones again,
when the program gives a seed.

```code
link "random" as random

send Whole { min = 1, max = 6 } to random get die
assert die.value ≥ 1 and die.value ≤ 6

send Shuffle { value = ["hearts", "spades", "clubs"], seed = 7 } to random get deck
send Shuffle { value = ["hearts", "spades", "clubs"], seed = 7 } to random get same
assert deck.value = same.value
```

## Handlers

Each takes an optional `seed`, and answers `value` and `next`.

| Handler | Takes | `value` |
|---|---|---|
| `Fraction` | | a number from 0 up to 1, and never 1 |
| `Fractions` | `count`, 0 to 100,000 | that many of them, in one list |
| `Whole` | `min`, `max` | a whole number from `min` to `max`, both included |
| `Pick` | `value`, a list | one of the list; `at` is its place in it |
| `Shuffle` | `value`, a list | the same things in another order |

Every whole number of `Whole`, every place of `Pick` and every order of
`Shuffle` is as likely as any other. A `Pick` from an empty list, a `min` above
`max` and a number that is not whole are an `Exception`.

For many at once ask for `Fractions`: one message, however many numbers.

## A seed

With a `seed`, a whole number from 0 up, the answer is the same each time: in the
interpreter, in a built program and in a browser. `next` is the seed to go on
with, so a game that keeps one can be played again from where it began:

```code
link "random" as random

seed = 2026
rolls ∈ Array of Number = []
loop turn over ["first", "second", "third"]
    send Whole { min = 1, max = 6, seed = seed } to random get roll
    rolls += roll.value
    if roll.next ≠ null, seed = roll.next
```

The module keeps nothing of it: what comes is in the seed alone, as in any other
value a program holds. Which numbers belong to a seed stays as it is for as long
as the first number of the release does.

Without a `seed`, `next` is null, and the numbers begin somewhere else in every
program. In a browser that place comes from the page's `crypto`.

## Not for secrets

Who sees enough of these numbers can work out the rest. A password, a token or a
code that is sent to somebody is `crypto`'s `RandomCode`.

## Building

```bash
cargo build --release
cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
```
