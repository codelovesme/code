# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
"""setup/install.sh, against a release page made up here."""

import http.server
import io
import os
import pathlib
import subprocess
import tarfile
import tempfile
import threading
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
PACKAGES = {
    "v3.1.0": ["x86_64-linux", "aarch64-macos"],
    "v3.1.1": ["x86_64-linux"],
}


def package(version, platform):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        script = f"#!/bin/sh\necho 'Code {version} (language 1.0)'\n".encode()
        info = tarfile.TarInfo(f"code-{version}-{platform}/code")
        info.size, info.mode = len(script), 0o755
        tar.addfile(info, io.BytesIO(script))
    return out.getvalue()


class Releases(http.server.BaseHTTPRequestHandler):
    def answer(self, body):
        if self.path == "/latest":
            self.send_response(302)
            self.send_header("Location", "/tag/v3.1.1")
            self.end_headers()
            return
        parts = self.path.split("/")
        found = b""
        if parts[1] == "tag":
            found = b"the page"
        elif parts[1] == "download":
            for platform in PACKAGES.get(parts[2], []):
                if parts[3] == f"code-{parts[2]}-{platform}.tar.gz":
                    found = package(parts[2], platform)
        self.send_response(200 if found else 404)
        self.send_header("Content-Length", str(len(found)))
        self.end_headers()
        if body:
            self.wfile.write(found)

    def do_GET(self):
        self.server.fetched += 1
        self.answer(True)

    def do_HEAD(self):
        self.answer(False)

    def log_message(self, *_):
        pass


class Setup(unittest.TestCase):
    def setUp(self):
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Releases)
        self.server.fetched = 0
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = pathlib.Path(folder.name)
        (self.dir / "repo/setup").mkdir(parents=True)
        (self.dir / "repo/Cargo.toml").write_text('[package]\nname = "code"\nversion = "3.1.0"\n')

    def install(self, version="", system="Linux", arch="X64"):
        for name in ("path", "output"):
            (self.dir / name).write_text("")
        ran = subprocess.run(
            ["bash", ROOT / "setup/install.sh"],
            capture_output=True,
            text=True,
            env={
                "PATH": os.environ["PATH"],
                "VERSION": version,
                "RUNNER_OS": system,
                "RUNNER_ARCH": arch,
                "RUNNER_TOOL_CACHE": str(self.dir / "tools"),
                "GITHUB_ACTION_PATH": str(self.dir / "repo/setup"),
                "GITHUB_PATH": str(self.dir / "path"),
                "GITHUB_OUTPUT": str(self.dir / "output"),
                "CODE_RELEASES": f"http://127.0.0.1:{self.server.server_port}",
            },
        )
        self.said = ran.stdout + ran.stderr
        if ran.returncode:
            return None
        home = pathlib.Path((self.dir / "path").read_text().strip())
        self.assertTrue((home / "code").exists())
        return (self.dir / "output").read_text().strip().removeprefix("version=")

    def test_without_a_version_it_is_the_actions_own(self):
        self.assertEqual(self.install(), "v3.1.0")

    def test_a_named_one_with_or_without_the_v(self):
        self.assertEqual(self.install("v3.1.1"), "v3.1.1")
        self.assertEqual(self.install("3.1.1"), "v3.1.1")
        self.assertEqual(self.server.fetched, 1, "the second time it is there already")

    def test_latest_is_the_newest_that_has_this_platform(self):
        self.assertEqual(self.install("latest"), "v3.1.1")
        self.assertEqual(self.install("latest", "macOS", "ARM64"), "v3.1.0")

    def test_what_there_is_no_package_for_is_said(self):
        self.assertIsNone(self.install("v3.1.1", "macOS", "ARM64"))
        self.assertIn("v3.1.1 has no package for aarch64-macos", self.said)
        self.assertIsNone(self.install("latest", "Windows", "X64"))
        self.assertIn("has no package for x86_64-windows", self.said)
        self.assertIsNone(self.install("latest", "macOS", "X64"))
        self.assertIn("no package for macOS on X64", self.said)
        self.assertIsNone(self.install("main"))
        self.assertIn("is not a release", self.said)


if __name__ == "__main__":
    unittest.main()
