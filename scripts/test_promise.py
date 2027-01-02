# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""scripts/promise.py, against a repository of a few files."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import promise  # noqa: E402

HELP = 'const HELP: &str = "\\\nusage:\n\ncommands:\n  run [path]    run\n                (more)\n  build [path]  build\n\n  -h  help";\n'
NOTES = "Language: 1.0, unchanged\n\n## Language\n\nNothing.\n\n## Tools\n\n## Modules\n"


class Promise(unittest.TestCase):
    def setUp(self):
        self.held = tempfile.TemporaryDirectory()
        self.addCleanup(self.held.cleanup)
        self.root = Path(self.held.name)
        self.git("init", "-q")
        self.write("Cargo.toml", '[package]\nversion = "3.0.0"\n')
        self.language("1.0")
        self.write("src/main.rs", HELP)
        self.contract("math", "Floor", "Round")
        self.write("tests/adds.code", "assert 1 + 1 = 2\n")
        self.write("tests/fail_power.code", "a = 2 ** 3\n")
        self.release("v3.0.0")

    def git(self, *args):
        subprocess.run(
            ["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "tag.gpgsign=false", *args],
            cwd=self.root, check=True, capture_output=True,
        )

    def write(self, path, text):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text)

    def language(self, version):
        self.write("src/lib.rs", f'pub const LANGUAGE_VERSION: &str = "{version}";\n')

    def number(self, version):
        self.write("Cargo.toml", f'[package]\nversion = "{version}"\n')

    def contract(self, module, *handlers):
        contracts = [{"name": name} for name in handlers]
        self.write(f"crates/modules/{module}/contract.json", json.dumps({"handler_contracts": contracts}))

    def release(self, tag):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", tag)
        self.git("tag", tag)
        self.git("commit", "-q", "--allow-empty", "-m", "after")

    def said(self, release=False):
        return "\n".join(promise.check(self.root, release=release))

    def test_nothing_changed(self):
        self.assertEqual(self.said(), "")

    def test_a_fixture_is_added_and_not_edited(self):
        self.write("tests/more.code", "assert true\n")
        self.assertEqual(self.said(), "")
        self.write("tests/adds.code", "assert 1 + 1 = 3\n")
        self.assertIn("tests/adds.code was edited since v3.0.0", self.said())
        # A second number adds to the language: old programs still mean the same.
        self.language("1.1")
        self.assertIn("tests/adds.code was edited", self.said())
        self.language("2.0")
        self.number("4.0.0")
        self.assertEqual(self.said(), "")

    def test_a_fixture_is_not_removed(self):
        (self.root / "tests/adds.code").unlink()
        self.assertIn("tests/adds.code is gone", self.said())

    def test_a_refusal_goes_when_the_language_gains_it(self):
        (self.root / "tests/fail_power.code").unlink()
        self.assertIn("tests/fail_power.code is gone", self.said())
        self.language("1.1")
        self.assertEqual(self.said(), "")

    def test_a_correction_is_named_for_the_release_it_goes_out_in(self):
        self.write("tests/adds.code", "assert 1 + 1 = 2.0\n")
        self.write(promise.CORRECTED, "# why\n3.0.1 tests/adds.code: it was wrong\n")
        self.assertEqual(self.said(), "")
        self.number("3.0.1")
        self.release("v3.0.1")
        self.assertEqual(self.said(), "")
        # Once out, the correction is what holds.
        self.write("tests/adds.code", "assert 1 + 1 = 4\n")
        self.assertIn("tests/adds.code was edited since v3.0.1", self.said())
        self.write(promise.CORRECTED, "tests/adds.code\n")
        with self.assertRaises(SystemExit):
            self.said()

    def test_a_handler_a_command_or_a_module_does_not_go_quietly(self):
        self.contract("math", "Floor")
        self.assertIn("`math` no longer answers `Round`: the release's first number", self.said())
        self.number("3.1.0")
        self.assertIn("no longer answers", self.said())
        self.number("4.0.0")
        self.assertEqual(self.said(), "")
        self.number("3.1.0")
        (self.root / "crates/modules/math/contract.json").unlink()
        self.assertIn("the module `math` is gone", self.said())
        self.contract("math", "Floor", "Round")
        self.write("src/main.rs", HELP.replace("  build [path]  build\n", ""))
        self.assertIn("the command `build` is gone", self.said())

    def test_what_is_added_moves_the_second_number(self):
        self.contract("math", "Floor", "Round", "Sine")
        self.assertEqual(self.said(), "")  # not being released yet
        self.number("3.0.1")
        self.assertIn("`math` answers `Sine`: the release's second number", self.said())
        self.number("3.1.0")
        self.assertEqual(self.said(), "")

    def test_the_notes_open_with_the_language(self):
        self.number("3.0.1")
        self.assertEqual(self.said(), "")
        self.assertIn("docs/releases/3.0.1.md is missing", self.said(release=True))
        self.write("docs/releases/3.0.1.md", NOTES)
        self.assertEqual(self.said(release=True), "")
        self.write("docs/releases/3.0.1.md", "# Code 3.0.1\n")
        self.assertIn("the first line is `Language: 1.0, unchanged`", self.said())
        self.write("docs/releases/3.0.1.md", NOTES.replace("## Tools\n\n", ""))
        self.assertIn("wants the parts", self.said())
        self.language("1.1")
        self.number("3.1.0")
        self.write("docs/releases/3.1.0.md", NOTES.replace("1.0", "1.1"))
        self.assertIn("the first line says otherwise", self.said())

    def test_the_notes_of_a_release_stay_as_they_went_out(self):
        self.write("docs/releases/3.0.0.md", NOTES.replace("unchanged", "the first one"))
        self.assertEqual(self.said(), "")

    def test_the_outline_has_what_can_be_read(self):
        self.contract("math", "Floor", "Round", "Sine")
        self.number("3.1.0")
        found = promise.changes(self.root, "v3.0.0")
        text = promise.outline(self.root, "v3.0.0", found)
        self.assertTrue(text.startswith("Language: 1.0, unchanged\n"))
        self.assertIn("- `math` answers `Sine`.", text)
        self.write("docs/releases/3.1.0.md", text)
        self.assertIn("a TODO is left", self.said())

    def test_the_tag_itself_is_held_to_the_release_before(self):
        self.contract("math", "Floor")
        self.number("3.1.0")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "v3.1.0")
        self.git("tag", "v3.1.0")
        self.assertIn("no longer answers", self.said())

    def test_no_promise_before_the_first_language_version(self):
        self.write("src/lib.rs", "")
        self.number("3.0.1")
        self.release("v3.0.1")
        self.language("1.0")
        self.number("4.0.0")
        self.write("tests/adds.code", "assert true\n")
        self.contract("math")
        self.assertEqual(self.said(), "")


if __name__ == "__main__":
    unittest.main()
