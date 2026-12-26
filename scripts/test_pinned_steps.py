# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
import unittest

import pinned_steps

COMMIT = "11d5960a326750d5838078e36cf38b85af677262"


def step(line):
    text = f"jobs:\n  a:\n    steps:\n      - {line}\n"
    return list(pinned_steps.problems(text))


class Pinned(unittest.TestCase):
    def test_a_commit_with_its_version_passes(self):
        self.assertEqual(step(f"uses: actions/checkout@{COMMIT} # v4.4.0"), [])
        self.assertEqual(step(f'uses: "a/b/c@{COMMIT}" # v1'), [])

    def test_a_tag_a_branch_and_a_short_commit_do_not(self):
        for ref in ("v4", "v4.4.0 # v4.4.0", "main", COMMIT[:12]):
            self.assertIn("full commit", step(f"uses: actions/checkout@{ref}")[0])

    def test_no_way_of_writing_it_hides_a_step(self):
        self.assertTrue(step("'uses': a/b@v1"))
        self.assertTrue(step("{ name: x, uses: a/b@v1 }"))
        self.assertTrue(list(pinned_steps.problems("jobs: { a: { uses: a/b/w.yml@v1 } }")))

    def test_a_commit_says_its_version(self):
        self.assertIn("which version", step(f"uses: actions/checkout@{COMMIT}")[0])

    def test_our_own_steps_and_images(self):
        self.assertEqual(step("uses: codelovesme/code/setup@v3.0.0"), [])
        self.assertTrue(step("uses: codelovesme/code/setup@main"))
        self.assertEqual(step("uses: ./.github/actions/llvm17-windows"), [])
        self.assertIn("digest", step("uses: docker://alpine:3")[0])

    def test_this_repository(self):
        self.assertFalse(pinned_steps.main())


if __name__ == "__main__":
    unittest.main()
