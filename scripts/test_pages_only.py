# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
import unittest

import pages_only


class PagesOnly(unittest.TestCase):
    def test_pages_alone(self):
        self.assertTrue(pages_only.pages_only(["site/index.html", "docs/reference/types.md", "README.md"]))

    def test_anything_else_runs_every_test(self):
        for other in ("src/parser.rs", "tests/emit.code", "crates/modules/dom/README.md", "Cargo.lock", ".github/workflows/ci.yml", "sitemap.rs"):
            self.assertFalse(pages_only.pages_only(["site/index.html", other]), other)

    def test_not_knowing_runs_every_test(self):
        self.assertFalse(pages_only.pages_only([]))
        self.assertEqual(pages_only.changed("no-such-commit"), [])
