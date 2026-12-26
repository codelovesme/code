# Testing and building in a pipeline

## GitHub Actions

```yaml
name: CI
on: [push, pull_request]
permissions:
  contents: read
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: codelovesme/code/setup@v2.41.2
      - run: code test && code build --release
```

The action installs Code, puts `code` on the path, and installs the modules
the project's `.code/lock.json` names. It keeps them in the runner's cache
until the lock changes, so commit the lock.

It installs the release it is named by: `setup@v2.41.2` is Code v2.41.2. Say
otherwise with an input:

| Input | Without it |
|---|---|
| `version` | the release the action is named by; `latest` is the newest there is for the machine |
| `project` | `.`, the folder that has the `.code` folder |

It works on Linux and Windows, x86_64 and ARM64, and on macOS with Apple
silicon. `code build` uses the C compiler GitHub's machines already have.
macOS and Windows packages come with every minor release; the small ones after
it can be for Linux only, and the action says so when there is none.

## Anywhere that runs containers

`ghcr.io/codelovesme/code` has the `code` command, the C compiler it builds
with, and `curl`, for Linux on x86_64 and ARM64:

```yaml
# .gitlab-ci.yml
test:
  image: ghcr.io/codelovesme/code:2.41.2
  script:
    - code install
    - code test
    - code build --release
```

```sh
docker run --rm -v "$PWD:/work" ghcr.io/codelovesme/code:2.41.2 code test
```

A tag is a release. `latest`, and a tag with fewer numbers, move to the newest
release they name. A project's modules are not in the image: `code install`
fetches them. Building for a web page (`--target wasm`) needs a linker the
image does not have.
