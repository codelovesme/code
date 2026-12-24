# `env` — the environment, as particles

Everything a program needs from outside itself and cannot write down: the
port to listen on, the database it talks to, the secret it signs with. A
program that hardcodes those runs in exactly one place, and a repository that
contains them has leaked them.

```code
link "env.so" as env
link "http_server.so" as srv

emit Get { name = "PORT", default = 8080 } to env get p
emit Listen { port = p.value } to srv get l
assert l.ok
```

## Handlers

```
Get     { name, default? } → EnvResult { name, value, found }
Require { name }           → EnvResult, or an Exception when it is unset
Args    {}                 → ArgsResult { value } — the words the program was started with
Config  { file }           → ConfigResult { ok, file, names } — optional, see below
```

| Case | `value` | `found` |
|---|---|---|
| set | the variable, read as the default's kind | `true` |
| unset, with a default | the default, verbatim | `false` |
| unset, no default | null | `false` |
| set but unreadable as the default's kind | — | an `Exception` |

`found` is reported even when a default filled the value in: whether the
variable was *set* is the one fact this module has that the program cannot
get any other way.

## The default says how to read it

The kind of the `default` decides how the variable is read:

| `default` | read as |
|---|---|
| a Number | a number — `"9090"` becomes `9090` |
| a Bool | `true`/`1`/`yes` or `false`/`0`/`no` |
| anything else, or absent | the string as it stands |

That is what makes the example above one emit rather than two. Without it the
program would get `"8080"` and have to turn it into a number — and the
language has no way to. (A general string→number parse belongs in a `strings`
or `json` module and would be welcome; it is not a reason for this module to
hand back the wrong kind in the meantime.)

**An unreadable value is an `Exception`, not a fallback.** `PORT=banana` with
a numeric default is a deployment mistake; quietly listening on 8080 instead
would hide it until someone wondered why nothing was reaching the service.
The program can still decide what that means — an `Exception` is a value, and
`is Exception` is the whole check.

## `Require`

`Get` is for what might not be there. `Require` is for what the program
cannot run without:

```code
emit Require { name = "DATABASE_URL" } to env get db
if db is Exception
    | say so and stop, rather than starting half-configured
    assert false
```

## Arguments

```code
link "env.so" as env
emit Args {} to env get args
name = "world"
if args.value ≠ [], name = args.value[0]
```

`./hello ada` and `code run hello.code -- ada` both give `["ada"]`: a list of
texts, the program's own name not among them. Words only — what `--flag` means
is the program's to decide. An application held inside a host sees the host's.

## Deliberately not here

- **No `Set`.** A program setting a variable in its own process affects only
  itself and whatever it spawns — which is nothing, since there is no process
  module. It would be a way to write something nobody can read.
- **No `List`.** Enumerating the environment is how a secret ends up in a log.
  Ask for what you need by name.
- **No `.env` file unless asked.** The shell, systemd, Docker and every CI
  runner already put variables in the environment, and this reads what they
  put there; a file is read only when `Config { file }` names one.

## A note on capability

A linked `env` module can read every variable in the process, including the
ones a program never asks for. That is the same trust a `link` already
implies — a native module runs in the program's own address space — but it is
worth saying out loud in the module that exists to touch secrets.

## Build

```sh
cargo build --release        # -> target/release/libenv.so
```

## One link, one environment

Unconfigured, a link reads the process environment. `Config { file }` points
it at a `.env` file instead, and from then on that link answers from the
file and nothing else — read as euglena reads `.env`: `KEY=VALUE` lines, blank
lines and `#` comments skipped, one pair of quotes taken off a value.

```code
link "env.so" as env
emit Config { file = "/srv/todo-api/.env" } to env get c
emit Require { name = "MONGO_URI" } to env get uri   | todo-api's, not the process's
```

This is for an application held inside a host. It shares the host's
process, so the process environment is the host's: two held applications
that each want their own `MAIL_FROM` cannot both have it there. Each link of
this module is its own instance (`code_abi.h` item 13), so each one's file is
its own, and nothing an application reads comes from another's. A file that
cannot be read is an `Exception`, and the link stays as it was.
