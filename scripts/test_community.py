# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import community

BASE = "https://github.com/someone/code-module-greet/releases/download/v1.0.0"


def release(name="greet", said=None):
    """What a release answers, by URL."""
    files = {f"{BASE}/{name}-linux-x86_64.so": b"machine", f"{BASE}/{name}-linux-x86_64.a": b"archive"}
    platforms = {
        "linux-x86_64": {"asset": f"{name}-linux-x86_64.so", "sha256": said or hashlib.sha256(b"machine").hexdigest()},
        "linux-x86_64-static": {"asset": f"{name}-linux-x86_64.a", "sha256": hashlib.sha256(b"archive").hexdigest()},
    }
    manifest = {"name": name, "version": "1.0.0", "abi_version": 2, "handlers": ["Greet"], "platforms": platforms,
                "capabilities": {"schema_version": 2, "handler_contracts": [
                    {"name": "Greet", "fields": [], "answers": [{"name": "GreetResult", "fields": []}]}]}}
    files[f"{BASE}/{name}.json"] = json.dumps(manifest).encode()

    def fetch(url):
        if url not in files:
            raise OSError(f"404 {url}")
        return files[url]

    return files, fetch


class Community(unittest.TestCase):
    def root(self, modules):
        root = Path(tempfile.mkdtemp())
        (root / "src").mkdir()
        (root / "community").mkdir()
        (root / "src/module_install.rs").write_text('pub const FIRST_PARTY: &[&str] = &[\n    "console",\n    "fs",\n];\n')
        (root / community.INDEX).write_text(community.written(modules))
        return root

    def entry(self, name="greet"):
        return community.released(f"{BASE}/{name}.json", "Greets whoever you name.", release(name)[1])[1]

    def test_a_release_becomes_an_entry_that_holds(self):
        entry = self.entry()
        self.assertEqual(entry["platforms"], ["linux-x86_64"])
        self.assertEqual(community.check(self.root({"greet": entry}), {}, release()[1]), [])

    def test_names_that_are_taken_or_look_like_it(self):
        ours = {"console", "fs"}
        for name, what in [("console", "has this name"), ("consle", "one letter away"), ("cosnole", "one letter away"),
                           ("../x", "a name is"), ("greet", None), ("ts", None)]:
            entry = {**self.entry(), "manifest": f"{BASE}/{name}.json"}
            found = community.wrong_with(name, entry, ours)
            self.assertTrue(any(what in f for f in found) if what else found == [], (name, found))

    def test_a_changed_release_and_a_changed_entry_are_refused(self):
        files, fetch = release()
        files[f"{BASE}/greet-linux-x86_64.a"] = b"another"
        self.assertIn("has the hash", community.check(self.root({"greet": self.entry()}), {}, fetch)[0])
        entry = {**self.entry(), "handlers": ["Greet", "More"]}
        self.assertIn("does not say", community.check(self.root({"greet": entry}), {}, release()[1])[0])

    def test_only_new_entries_are_fetched(self):
        def gone(url):
            raise OSError("404")

        entry = self.entry()
        root = self.root({"greet": entry})
        self.assertEqual(community.check(root, {"greet": entry}, gone), [])
        self.assertEqual(community.check(root), [])
        self.assertIn("404", community.check(root, {}, gone)[0])

    def test_a_manifest_without_a_contract_is_refused(self):
        files, fetch = release()
        manifest = json.loads(files[f"{BASE}/greet.json"])
        del manifest["capabilities"]
        files[f"{BASE}/greet.json"] = json.dumps(manifest).encode()
        self.assertIn("takes and answers", community.check(self.root({"greet": self.entry()}), {}, fetch)[0])

    def test_a_manifest_that_names_a_path_is_refused(self):
        files, fetch = release()
        manifest = json.loads(files[f"{BASE}/greet.json"])
        manifest["platforms"]["linux-x86_64"]["asset"] = "../../x"
        files[f"{BASE}/greet.json"] = json.dumps(manifest).encode()
        with self.assertRaisesRegex(ValueError, "plain file name"):
            community.released(f"{BASE}/greet.json", "", fetch)


if __name__ == "__main__":
    unittest.main()
