#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
"""Run the lesson's exact assembled scripts in an empty Linux x86_64 project.

Usage: python3 site/check_first_program.py /absolute/path/to/built-site
Installs the newest published CLI with cdlvsm, as the lesson does, into a home
of its own, beside a `code` that is somebody's editor. Needs
sh/curl/tar/cc/network. No source-built CLI/modules or existing
project/cache is used.
"""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile


def main():
    if len(sys.argv) != 2 or platform.system() != 'Linux' or platform.machine() != 'x86_64':
        raise SystemExit(__doc__)
    site = Path(sys.argv[1]).resolve(strict=True)
    assets = site / 'lesson-examples/first-program'
    script = assets / 'start.sh'
    with tempfile.TemporaryDirectory(prefix='code-lesson-219 space-') as directory:
        root = Path(directory)
        home, editor = root / 'home', root / 'editor'
        home.mkdir()
        editor.mkdir()
        (editor / 'code').write_text('#!/bin/sh\necho "this is the editor"\nexit 1\n')
        (editor / 'code').chmod(0o755)
        env = {key: value for key, value in os.environ.items()
               if not key.startswith(('CODE_', 'CDLVSM_', 'XDG_')) and key != 'PREFIX'}
        env.update(HOME=str(home), PATH=f"{editor}:{env['PATH']}",
                   CDLVSM_NO_SYSTEM_INSTALL='1', CODE_CACHE='1',
                   CODE_CACHE_DIR=str(root / 'cache'))
        result = subprocess.run(['sh', str(script)], cwd=root, env=env,
                                text=True, capture_output=True, check=True)
        version = re.search(r'^Code v(\d+\.\d+\.\d+)(?: \(language \d+\.\d+\))?$', result.stdout, re.M)
        if not version or result.stdout.splitlines().count('hello, world') != 3:
            raise AssertionError(result.stdout)
        version = version[1]
        cli = home / '.local/bin/cdlvsm-code'
        bundle = cli.resolve(strict=True).parent
        assert (bundle / 'code-driver').is_file()
        assert not (home / '.local/bin/code').exists()
        project = root / 'hello'
        assert (project / 'main.code').read_bytes() == (assets / 'hello.code').read_bytes()
        console = json.loads((project / '.code/lock.json').read_text())['modules']['console']
        assert console['version'] == version
        assert console['source'] == f'https://github.com/codelovesme/code/releases/tag/v{version}'
        installed = project / '.code/modules/console' / console['version'] / console['asset']
        assert hashlib.sha256(installed.read_bytes()).hexdigest() == console['sha256']

        def run(arguments, expected=None):
            answer = subprocess.run([str(cli), *arguments], cwd=project, env=env,
                                    text=True, capture_output=True, check=True)
            if expected is not None:
                assert answer.stdout.strip() == expected, answer.stdout
            return answer.stdout

        assert json.loads(run(['check'])) == {'schema_version': 1, 'diagnostics': []}
        source = (project / 'main.code').read_text()
        (project / 'main.code').write_text(source.replace('name = "world"', 'name = "Ada"'))
        assert json.loads(run(['check'])) == {'schema_version': 1, 'diagnostics': []}
        run(['run', '--interpret'], 'hello, Ada')
        run(['run'], 'hello, Ada')
        run(['build', '--release'])
        answer = subprocess.run([str(project / 'build/hello')], cwd=project, env=env,
                                text=True, capture_output=True, check=True)
        assert answer.stdout.strip() == 'hello, Ada'
        for name in ['code', 'code-driver']:
            print(f'Public v{version} {name} SHA256: {hashlib.sha256((bundle / name).read_bytes()).hexdigest()}')
    print('Lesson 1: exact displayed/downloaded commands, fresh public CLI/console hash, '
          'checks, original/edited interpreter + cached/native runs passed')


if __name__ == '__main__':
    try:
        main()
    except subprocess.CalledProcessError as error:
        print(error.stdout or '', file=sys.stderr)
        print(error.stderr or '', file=sys.stderr)
        raise SystemExit(f'Command failed ({error.returncode}): {error.cmd}')
