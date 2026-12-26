# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
"""Has the author of a pull request agreed to CLA.md?

Run by .github/workflows/cla.yml, from `main` and never from the pull request.
Answers with a commit status, which the ruleset on `main` requires, and records
a signature in signatures.json on the `cla-signatures` branch. No outside
service, no stored token. Everything GitHub sends is read from the event file.
"""

import base64
import datetime
import json
import os
import subprocess
import sys
import urllib.parse

SENTENCE = "I have read the contributor agreement and I agree to it."
CONTEXT = "Contributor agreement"
BRANCH = "cla-signatures"
FILE = "signatures.json"
VERSION = 1
DEPENDABOT = 49699333


def gh(method, path, body=None):
    done = subprocess.run(
        ["gh", "api", "-X", method, path] + (["--input", "-"] if body is not None else []),
        input=json.dumps(body) if body is not None else None,
        text=True,
        capture_output=True,
    )
    if done.returncode != 0:
        raise RuntimeError(f"{method} {path}: {done.stderr.strip()}")
    return json.loads(done.stdout) if done.stdout.strip() else None


def said_yes(comment):
    """The sentence and nothing else, however it was wrapped or quoted."""
    words = " ".join(line.lstrip("> ") for line in comment.splitlines())
    return " ".join(words.split()).rstrip(".").lower() == SENTENCE.rstrip(".").lower()


def read_signatures(api, repo):
    file = api("GET", f"repos/{repo}/contents/{FILE}?ref={BRANCH}")
    return json.loads(base64.b64decode(file["content"])), file["sha"]


def is_signed(signatures, user):
    # By number: an account can be renamed, and its old name taken by another.
    return any(entry["id"] == user["id"] for entry in signatures)


def run(event, name, api=gh, today=None):
    repo = event["repository"]["full_name"]
    owner = event["repository"]["owner"]["id"]
    if name == "issue_comment":
        if "pull_request" not in event["issue"]:
            return "not a pull request"
        number = event["issue"]["number"]
        pull = api("GET", f"repos/{repo}/pulls/{number}")
        comment = event["comment"]
        signing = comment["user"]["id"] == pull["user"]["id"] and said_yes(comment["body"])
        if not signing:
            return "not a signature"
    else:
        # A run for a fork's pull request does not say which one it was for.
        ran = event["workflow_run"]
        head = urllib.parse.quote(
            f"{ran['head_repository']['owner']['login']}:{ran['head_branch']}"
        )
        pulls = api("GET", f"repos/{repo}/pulls?state=open&head={head}")
        pull = next((p for p in pulls if p["head"]["sha"] == ran["head_sha"]), None)
        if pull is None:
            return "no open pull request at this commit"
        number = pull["number"]
        signing = False
    author = pull["user"]

    def status(state, description):
        api(
            "POST",
            f"repos/{repo}/statuses/{pull['head']['sha']}",
            {
                "state": state,
                "context": CONTEXT,
                "description": description,
                "target_url": f"https://github.com/{repo}/blob/main/CLA.md",
            },
        )

    if author["id"] == owner:
        status("success", "The owner needs no agreement")
        return "owner"
    # GitHub's own updater (.github/dependabot.yml) changes version numbers and
    # has nothing to sign. The id is the account's, so no name can pass for it.
    if author["id"] == DEPENDABOT:
        status("success", "Dependabot's updates need no agreement")
        return "dependabot"

    signatures, sha = read_signatures(api, repo)
    if is_signed(signatures, author):
        status("success", f"{author['login']} has agreed")
        return "already signed"

    if signing:
        entry = {
            "account": author["login"],
            "id": author["id"],
            "date": today or datetime.date.today().isoformat(),
            "version": VERSION,
            "comment": comment["html_url"],
        }
        for last in (False, False, True):
            text = json.dumps([*signatures, entry], indent=2) + "\n"
            change = {
                "message": f"{author['login']} agreed to the contributor agreement",
                "content": base64.b64encode(text.encode()).decode(),
                "sha": sha,
                "branch": BRANCH,
            }
            try:
                api("PUT", f"repos/{repo}/contents/{FILE}", change)
                break
            except RuntimeError:
                # `sha` is the file that was read. Had another signature come
                # in since, GitHub refuses, and neither is lost.
                if last:
                    raise
                signatures, sha = read_signatures(api, repo)
        status("success", f"{author['login']} has agreed")
        return "signed"

    status("failure", "Waiting for the author's agreement: see the comment")
    comments = api("GET", f"repos/{repo}/issues/{number}/comments?per_page=100")
    if not any(SENTENCE in c["body"] and c["user"]["type"] == "Bot" for c in comments):
        api(
            "POST",
            f"repos/{repo}/issues/{number}/comments",
            {
                "body": f"Thank you, @{author['login']}. Before this can merge, please read the "
                f"[contributor agreement](https://github.com/{repo}/blob/main/CLA.md). You keep "
                "the copyright in your work, and you are asked once. To agree, post this "
                f"sentence on its own as a comment:\n\n> {SENTENCE}"
            },
        )
    return "asked"


if __name__ == "__main__":
    with open(os.environ["GITHUB_EVENT_PATH"]) as file:
        print(run(json.load(file), os.environ["GITHUB_EVENT_NAME"]))
    sys.exit(0)
