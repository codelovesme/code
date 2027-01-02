# `fs` — files under a sandboxed base

Read, write, list and remove files and directories — all of them **inside**
one base directory that `Config` establishes. There is no way to name a path
outside it.

```code
link "fs" as fs

send Config { base_path = "/var/lib/myapp" } to fs

send WriteFile { path = "notes/today.md", content = "# hi" } to fs get w
send ReadFile  { path = "notes/today.md" } to fs get r
assert r.content = "# hi"
```

## Handlers

```
Config     { base_path }        → ConfigResult     { ok, base_path }
ReadFile   { path }             → FileContent      { path, content }
WriteFile  { path, content }    → WriteResult      { path, bytes }
DeleteFile { path }             → DeleteResult     { path, existed }
CreateDir  { path }             → CreateDirResult  { path }
RemoveDir  { path }             → RemoveDirResult  { path, existed }
ListDir    { path }             → DirListing       { path, entries }
Exists     { path }             → ExistsResult     { path, exists, is_file, is_dir }
```

- `Config` is the setup particle — a stateful module. `Config.base_path` is
  created if it doesn't exist, and every other handler is an `Exception`
  until `Config` has run (a filesystem module with an implicit writable root
  is a footgun).
- `DirListing.entries` is `[{ name, is_dir }]`, sorted by name.
- `DeleteFile` / `RemoveDir` are idempotent: an absent target answers
  `existed = false`, not an `Exception`. Both are recursive for `RemoveDir`.
- `WriteFile` creates missing parent directories, then writes atomically —
  to a hidden sibling temp file, then `rename` — so a reader never sees a
  half-written file. It is a full overwrite, not an append.

## The sandbox

Every `path` is resolved *relative to* `base_path`, always:

| given | resolves to |
|---|---|
| `notes/x.md` | `<base>/notes/x.md` |
| `/notes/x.md` | `<base>/notes/x.md` — a leading `/` is dropped, not honored |
| `a/../b` | `<base>/b` |
| `../secret` | **`Exception`** — climbs above the base |
| `""` | `<base>` itself (list it, check it) |

`..` is allowed as long as the result stays inside; it is only refused when
it would leave.

**Links.** A symbolic link on the way is followed only when it lands inside
the base: a link that leads out, or to nothing, makes the call an
`Exception` — reading, writing, making a directory, `Exists`, `ListDir`
through it. So a link dropped into the base (by an unpacked archive, a
clone, an upload) cannot carry a read or a write outside it. `DeleteFile`
and `RemoveDir` on a link remove the link itself, never what it points at.
`ListDir` reports a link as `is_dir` only when it leads to a directory
inside. `WriteFile`'s temp file is created fresh (`O_EXCL`), so a link
planted at its name is never followed.

The check and the use are two steps: a program that can swap links inside
the base while another reads it can still race them. The base is for one
program's files; who may ask for which of them is that program's rule.

## Text only

`ReadFile` and `WriteFile` deal in UTF-8 strings, because the value model
has strings and no byte type. A file whose bytes are not valid UTF-8 is a
`ReadFile` `Exception`. Binary files are out of scope.

## The decisions, and why

**No `stat`, no permissions, no making links, no watching.** `Exists` covers "is it
there, and is it a file or a directory".

## Build

```sh
cargo build --release        # -> target/release/libfs.so
```
