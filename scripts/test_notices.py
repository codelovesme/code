# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
import unittest

import notices


class Notices(unittest.TestCase):
    def test_the_line_goes_first_and_only_once(self):
        once = notices.with_notice("a.rs", "//! A module.\n")
        self.assertEqual(once, f"// {notices.LINE}\n//! A module.\n")
        self.assertEqual(notices.with_notice("a.rs", once), once)

    def test_it_goes_after_a_first_line_that_names_the_program(self):
        once = notices.with_notice("a.sh", "#!/bin/sh\necho\n")
        self.assertEqual(once, f"#!/bin/sh\n# {notices.LINE}\necho\n")
        self.assertEqual(notices.with_notice("a.sh", once), once)
        self.assertTrue(notices.with_notice("a.rs", "#![no_std]\n").startswith("// "))

    def test_which_files_have_one(self):
        for name in ("src/runtime.c", "web/runtime.mjs", "scripts/a.py", "editor/zed/src/lib.rs"):
            self.assertTrue(notices.wants(name), name)
        for name in ("tests/a.code", "templates/module/src/lib.rs", "README.md",
                     "editor/tree-sitter-code/src/parser.c"):  # fmt: skip
            self.assertFalse(notices.wants(name), name)

    def test_a_package_names_no_other_license(self):
        self.assertTrue(notices.names_another("a/Cargo.toml", 'name = "a"\nlicense = "MIT"\n'))
        self.assertFalse(notices.names_another("a/Cargo.toml", 'license-file = "LICENSE"\n'))
        self.assertTrue(notices.names_another("package.json", '{ "license": "MIT" }'))


if __name__ == "__main__":
    unittest.main()
