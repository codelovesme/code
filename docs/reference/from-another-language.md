# Coming from another language

The things a JavaScript or Python programmer reaches for first, and how each is
written in Code. The left is JavaScript; what it does in Python differs little.

## A function

```js
function area(width, height) {
    return width * height
}

const room = area(3, 4)
```

```code
Area { width ∈ Number, height ∈ Number } =>
    return Result { value = width * height }

send Area { width = 3, height = 4 } to this get room
assert room.value = 12
```

A handler answers a particle: an object with a name. You send one with `send`,
and `get` names the answer. The fields are given by name, so their order never
matters, and the answer is a value with a name too. Because both are plain
data, any call can be traced, replayed, or answered by a module instead.

Where you would raise an event, publish or call back, write
[`emit`](particles.md#emit): it goes to whoever handles it, once the work at hand
is done.

The cost: a `send` is a statement, so calls do not nest inside an expression.

## `if` and `else`

```js
if (score >= 50) {
    result = "passed"
} else {
    result = "failed"
}
```

```code
score = 72
result = "failed"
if score ≥ 50, result = "passed"
assert result = "passed"
```

There is no `else`. Give the name its usual value and change it, or write a
second `if` with the other condition. Inside a handler, a run of `if …, return …`
says "the first that fits":

```code
Grade { score ∈ Number } =>
    if score ≥ 90, return Letter { value = "A" }
    if score ≥ 80, return Letter { value = "B" }
    return Letter { value = "F" }

send Grade { score = 85 } to this get grade
assert grade.value = "B"
```

`≥` is one character. The editors and the playground write it for you when you
type `>=`; see [Typing the symbols](operators.md#typing-the-symbols).

## `while`

```js
let n = 100
while (n > 10) {
    n = n / 2
}
```

```code
n = 100
loop
    if n ≤ 10, break
    n = n / 2
assert n = 6.25
```

There is one loop. With nothing after it, it goes on until a `break`.

## `for` over a list or an object

```js
for (const [i, name] of names.entries()) {
    line += `${i + 1}. ${name} `
}
for (const [key, value] of Object.entries(ages)) {
    line += `${key} is ${value}`
}
```

```code
names = ["ada", "alan"]
ages = { ada = 36 }
line = ""
loop i, name over names
    place = i + 1
    line += "$place. $name "
loop key, value over ages
    line += "$key is $value"
assert line = "1. ada 2. alan ada is 36"
```

One name after `loop` is the value; with two, the first is its place or its
key. A text takes names, `$place`, and not sums, so the sum gets a name first.

## Counting

```js
for (let i = 0; i < 3; i++) {
    squares.push(i * i)
}
```

```code
link "arrays" as arrays

squares = []
send Range { until = 3 } to arrays get turns
loop i over turns.value
    squares += i * i
assert squares = [0, 1, 4]
```

`arrays` makes the list to walk. `+=` puts a value at the end of a list.

## Adding up, `map` and `filter`

```js
const total = prices.reduce((sum, p) => sum + p, 0)
const dear = prices.filter(p => p > 10)
const doubled = prices.map(p => p * 2)
```

```code
prices = [5, 20, 30]
total = 0
dear = []
doubled = []
loop price over prices
    total += price
    if price > 10, dear += price
    doubled += price * 2
assert total = 55
assert dear = [20, 30]
assert doubled = [10, 40, 60]
```

A name given before the loop is still there after it, so what a loop collects
is an ordinary name. A handler cannot be handed over as a value, so there is no
`map` that takes one.

## Changing a field

```js
const saved = user
user.name = "Alan"
saved.name          // "Alan": they are the same object
```

```code
user = { name = "Ada", tags = ["admin"] }
saved = user
user.name = "Alan"
user.tags += "editor"
assert user = { name = "Alan", tags = ["admin", "editor"] }
assert saved = { name = "Ada", tags = ["admin"] }
```

The line looks the same and touches less: it changes the variable `user` and
nothing else. Nobody holds a reference to anybody's value, so `saved` is still
what was saved. The same goes for what a loop hands you: to change the list,
write `users[i].name = …`.

## `try` and `catch`

```js
try {
    result = divide(10, 0)
} catch (error) {
    message = error.message
}
```

```code
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

message = ""
send Divide { a = 10, b = 0 } to this get result
if result ∈ Exception, message = result.message
assert message = "division by zero"
```

An error ends the handler it happened in and comes back as its answer, an
`Exception`. Ask about it in the lines straight under the `send`, as here. If you
do not, it goes up from there, as something thrown does.

A `try` around a whole function is the last part of a handler:

```code
Half { of ∈ Number, by ∈ Number } =>
    return Answer { value = of / by }
    Exception { message ∈ String, … } =>
        return Answer { value = message }

send Half { of = 10, by = 0 } to this get half
assert half.value = "division by zero"
```

What nobody takes goes to the program's own `Exception … =>`. Without one it is
lost, and nothing is printed. See [Errors](errors.md).

## Data from outside

```js
const user = JSON.parse(text)
greeting = "Hello, " + user.name
```

```code
link "json" as json

text = "{ \"name\": \"Ada\", \"id\": 7 }"
send Parse { text = text } to json get parsed
user ∈ { name ∈ String, … } = parsed.value
greeting = "Hello, " + user.name
assert greeting = "Hello, Ada"
```

JSON may hold anything, so say once what you expect. The value is looked at
there, as the program runs, and what is something else is a failure at that
line, not three functions later. `…` says it may have more fields. See
[Types](types.md).

## `import`

With a file of your own beside the program:

```code shapes.code
| shapes.code
Area { width ∈ Number, height ∈ Number } =>
    return Result { value = width * height }
```

```js
import { area } from "./shapes.js"
import * as strings from "strings"
```

```code
link "shapes" as shapes
link "strings" as strings

send Area { width = 3, height = 4 } to shapes get room
send Upper { value = "ada" } to strings get name
assert room.value = 12
assert name.value = "ADA"
```

Your own file and a module are linked alike, and you send to the name you gave.
`code install strings` fetches a module. Only handlers cross: a file's variables
stay its own.

## `print`

```js
console.log("Hello, " + name)
```

```code
link "console" as term

name = "Ada"
emit Print { value = "Hello, $name" } to term
```

The language itself does no input or output. Whatever reaches outside is a
module, so a program's first lines say what it can touch.

## Smaller things

| You would write | In Code |
|---|---|
| `let x = 1`, `const x = 1` | `x = 1`: it makes the name, and changes it afterwards |
| `x == 1`, `x !== 1` | `x = 1`, `x ≠ 1` |
| `a && b`, `a \|\| b`, `!a` | `a and b`, `a or b`, `not a` |
| `// a comment` | `\| a comment` |
| `null`, `undefined`, `None` | `null` |
| `list[0]`, `list[list.length - 1]` | `list[0]`, `list[length - 1]` |
| `list.slice(1)` | `list[1, length)` |
| `` `Hi ${name}` ``, `f"Hi {name}"` | `"Hi $name"` |
| `typeof x === "number"` | `x ∈ Number` |
| `list.includes(x)` | `Contains` of [`arrays`](../../crates/modules/arrays/README.md) |
| `r?.name`, when `r` may be one of two answers | `if r ∈ Found, … r.name` |
| `interface Point { x: number }` | `type Point = { x ∈ Number }` |
| `process.exit(1)`, `sys.exit(1)` | `send Exit { code = 1 } to core` |
| `bus.publish("ordered", order)` | `emit Ordered { … }`, heard by every handler of `Ordered` |
| `async`, `await` | nothing: a module waits, and sends a particle when it has something |

What is left out, and why, is on
[a page of its own](left-out.md).
