# Security

## Reporting a vulnerability

Please report it privately: on the repository's **Security** tab, choose
[Report a vulnerability](https://github.com/codelovesme/code/security/advisories/new).
Only the owner sees it. Please do not open a public issue first.

Say which release it is (`cdlvsm-code --version`), which platform, and give the
smallest program or file that shows it.

## What counts

- **The runtime:** a Code program or its input that reads or writes memory it
  should not, or runs code it should not, interpreted or compiled.
- **The module loader and `code install`:** a module that is loaded or accepted
  although its name, source or hash does not match what was asked for or locked.
- **The browser host** (`host.mjs`, `code-wasm`): a page or a hosted program that
  gets past what its host allows it.
- **First-party modules:** a module that does more than its handlers say, such as
  a path that leaves the directory `fs` was given, or a request header an input
  can forge.

A native module is ordinary machine code and is as trusted as the program that
links it. That it can do anything the process can is not a vulnerability.

## What to expect

One person maintains Code. You will get an answer as soon as they have read the
report, usually within a week. They will tell you whether it is confirmed and
when a fix is out, and credit you in the release notes unless you would rather
not be named.

Fixes go into the newest release. Older releases do not get fixes of their own.
