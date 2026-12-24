# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
import base64
import json
import pathlib
import unittest
import urllib.parse

import cla

OWNER = {"login": "codelovesme", "id": 1}
ADA = {"login": "ada", "id": 2}
REPO = {"full_name": "codelovesme/code", "owner": OWNER}


class GitHub:
    """What cla.py asks GitHub for, answered from memory."""

    def __init__(self, author, signatures=()):
        self.pull = {"number": 7, "user": author, "head": {"sha": "abc"}}
        self.signatures = list(signatures)
        self.statuses, self.comments, self.busy = [], [], []

    def __call__(self, method, path, body=None):
        if "/contents/" in path and method == "GET":
            text = json.dumps(self.signatures).encode()
            return {"content": base64.b64encode(text).decode(), "sha": "s1"}
        if "/contents/" in path:
            assert body["sha"] == "s1" and body["branch"] == "cla-signatures"
            if self.busy:
                self.signatures.append(self.busy.pop())
                raise RuntimeError("409: signatures.json does not match s1")
            self.signatures = json.loads(base64.b64decode(body["content"]))
        elif "/pulls?" in path:
            who = urllib.parse.quote(self.pull["user"]["login"])
            assert path.endswith(f"&head={who}%3Afix"), path
            return [self.pull]
        elif "/pulls/" in path:
            return self.pull
        elif "/comments?" in path:
            return [{"body": text, "user": {"type": "Bot"}} for text in self.comments]
        elif "/statuses/abc" in path:
            self.statuses.append(body["state"])
        elif path.endswith("/issues/7/comments"):
            self.comments.append(body["body"])
        else:
            raise AssertionError(path)

    def pushed(self, sha="abc"):
        ran = {
            "head_repository": {"owner": self.pull["user"]},
            "head_branch": "fix",
            "head_sha": sha,
        }
        return cla.run({"repository": REPO, "workflow_run": ran}, "workflow_run", self)

    def comment(self, user, text):
        event = {
            "repository": REPO,
            "action": "created",
            "issue": {"number": 7, "pull_request": {}},
            "comment": {"user": user, "body": text, "html_url": "https://example.com/c"},
        }
        return cla.run(event, "issue_comment", self, today="2026-12-23")


class Agreement(unittest.TestCase):
    def test_an_author_who_has_not_signed_is_blocked_and_asked_once(self):
        hub = GitHub(ADA)
        hub.pushed()
        hub.pushed()
        self.assertEqual(hub.statuses, ["failure", "failure"])
        self.assertEqual(len(hub.comments), 1)
        self.assertIn(cla.SENTENCE, hub.comments[0])

    def test_the_sentence_unblocks_and_is_recorded(self):
        hub = GitHub(ADA)
        self.assertEqual(hub.comment(ADA, f"> {cla.SENTENCE}\n"), "signed")
        self.assertEqual(hub.statuses, ["success"])
        entry = hub.signatures[0]
        self.assertEqual((entry["account"], entry["date"]), ("ada", "2026-12-23"))

    def test_two_signatures_at_once_are_both_kept(self):
        hub = GitHub(ADA)
        hub.busy = [{"account": "eve", "id": 3}]
        hub.comment(ADA, cla.SENTENCE)
        self.assertEqual([entry["account"] for entry in hub.signatures], ["eve", "ada"])

    def test_nobody_is_asked_again_even_under_a_new_name(self):
        hub = GitHub({"login": "ada-l", "id": 2}, [{"account": "ada", "id": 2}])
        self.assertEqual(hub.pushed(), "already signed")
        self.assertEqual((hub.statuses, hub.comments), (["success"], []))

    def test_only_the_author_can_sign_and_only_with_the_sentence(self):
        hub = GitHub(ADA)
        hub.comment({"login": "eve", "id": 3}, cla.SENTENCE)
        hub.comment(ADA, "I agree")
        hub.comment(ADA, f"I do not say: {cla.SENTENCE}")
        self.assertEqual((hub.signatures, hub.statuses), ([], []))

    def test_a_run_for_an_older_commit_says_nothing(self):
        hub = GitHub(ADA)
        hub.pushed(sha="older")
        self.assertEqual((hub.statuses, hub.comments), ([], []))

    def test_the_owner_is_not_blocked(self):
        hub = GitHub(OWNER)
        self.assertEqual(hub.pushed(), "owner")
        self.assertEqual((hub.statuses, hub.comments), (["success"], []))

    def test_dependabot_is_not_blocked_but_its_name_alone_is_not_enough(self):
        hub = GitHub({"login": "dependabot[bot]", "id": 49699333})
        self.assertEqual(hub.pushed(), "dependabot")
        self.assertEqual((hub.statuses, hub.comments), (["success"], []))
        hub = GitHub({"login": "dependabot[bot]", "id": 4})
        hub.pushed()
        self.assertEqual(hub.statuses, ["failure"])

    def test_the_agreement_shows_the_sentence_and_version_checked_here(self):
        text = (pathlib.Path(__file__).parents[2] / "CLA.md").read_text()
        self.assertIn(f"> {cla.SENTENCE}\n", text)
        self.assertIn(f"\nVersion {cla.VERSION}\n", text)


if __name__ == "__main__":
    unittest.main()
