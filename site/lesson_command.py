# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""`cdlvsm code ...`, for a lesson's own commands, as the `code` under test."""
import os
import shlex


def path_with(cli, folder):
    """PATH with a `cdlvsm` in `folder` that passes its words on to `cli`."""
    folder.mkdir()
    command = folder / 'cdlvsm'
    command.write_text(f'#!/bin/sh\nshift\nexec {shlex.quote(str(cli))} "$@"\n')
    command.chmod(0o755)
    return f"{folder}:{os.environ['PATH']}"
