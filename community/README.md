# Community modules

`modules.json` lists modules other people publish. A module in it installs by
name, `code install <name>`, and is shown in the site's
[module catalog](https://code.codeloves.me/catalog.html), marked as a
community module. A module needs no listing to be used: any one installs by the
URL of its manifest.

## Listing yours

Publish it first: [`templates/module/`](../templates/module/README.md) is a
working module with the workflow that does it. Then, in a fork of this
repository:

```sh
python3 scripts/community.py add \
    https://github.com/YOU/code-module-greet/releases/download/v1.0.0/greet.json \
    "Greets whoever you name."
```

It reads your release, writes the entry, and tells you what is wrong if
something is. Open a pull request with the change. A new version is the same
command and another pull request; the description may be left out.

## What is checked

By CI, on every entry a pull request adds or changes:

- the manifest is at a tag of a GitHub release, and the repository is public;
- the name is free: no first-party module has it, and none is one letter away
  from it;
- every file the manifest names is there and has the hash it says;
- the manifest says what each handler takes and answers, which a program that
  links the module is checked against;
- the entry says what the manifest says.

By the owner, before merging: that the repository holds the module's source and
a license, and that the module does what its description says. **It is not an
audit.** A native module runs with all the rights of the program that links it,
so read what you install, as with any package.

## What is pinned

An entry carries the hash of the manifest, and the manifest the hash of every
file. What installs by name is therefore exactly what was listed: an author, or
someone who took over their account, cannot change it without a pull request
here. That is what a signature would have added, so there is none.
`.code/lock.json` records the manifest's URL and the hash of the installed file.

An entry whose module turns out to be harmful, or whose release is gone, is
taken out. Projects that already have it keep their copy and their lock.
