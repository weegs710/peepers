import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


CI = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("downloads", CI / "downloads.py")
downloads = importlib.util.module_from_spec(spec)
spec.loader.exec_module(downloads)
COMMIT = "a" * 40


class DownloadsTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for filename in downloads.PACKAGES.values():
            (self.root / filename).write_bytes(b"package fixture")
        (self.root / "peepers-source.tar.gz").write_bytes(b"source fixture")
        self.identity = {"commit": COMMIT, "version": "0.1.0", "revision": 123,
                         "source_sha256": downloads.digest(self.root / "peepers-source.tar.gz")}
        for distro in downloads.PACKAGES:
            (self.root / f"source-{distro}.json").write_text(json.dumps(self.identity))

    def test_complete_set_verifies_and_detects_tampering(self):
        downloads.prepare(self.root, COMMIT)
        downloads.verify(self.root, COMMIT)
        (self.root / downloads.PACKAGES["arch"]).write_bytes(b"changed")
        with self.assertRaises(ValueError):
            downloads.verify(self.root, COMMIT)

    def test_incomplete_set_is_rejected(self):
        (self.root / downloads.PACKAGES["fedora"]).unlink()
        with self.assertRaises(FileNotFoundError):
            downloads.prepare(self.root, COMMIT)

    def test_mixed_commits_are_rejected(self):
        self.identity["commit"] = "b" * 40
        (self.root / "source-arch.json").write_text(json.dumps(self.identity))
        with self.assertRaises(ValueError):
            downloads.prepare(self.root, COMMIT)

    def test_wrong_commit_and_source_are_rejected(self):
        with self.assertRaises(ValueError):
            downloads.prepare(self.root, "b" * 40)
        (self.root / "peepers-source.tar.gz").write_bytes(b"other source")
        with self.assertRaises(ValueError):
            downloads.prepare(self.root, COMMIT)

    def publish(self, status="ahead", release="present"):
        downloads.prepare(self.root, COMMIT)
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        # Record every request so the test can detect unintended remote writes.
        fake = bin_dir / "gh"
        fake.write_text("""#!/usr/bin/env python3
import json, os, sys
with open(os.environ['GH_CALLS'], 'a') as log:
    log.write(json.dumps(sys.argv[1:]) + '\\n')
if sys.argv[1] == 'api' and '/releases/tags/' in sys.argv[2]:
    if os.environ['RELEASE'] != 'present':
        print('(HTTP ' + os.environ['RELEASE'] + ')', file=sys.stderr)
        sys.exit(1)
    print('{}')
elif sys.argv[1] == 'api' and '/compare/' in sys.argv[2]:
    print(os.environ['RELATIONSHIP'])
""")
        fake.chmod(0o755)
        calls = self.root / "calls.jsonl"
        result = subprocess.run(["bash", str(CI / "publish.sh"), str(self.root), COMMIT],
                                env={**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}",
                                     "GH_REPO": "example/peepers", "GH_CALLS": str(calls),
                                     "RELATIONSHIP": status, "RELEASE": release},
                                capture_output=True, text=True)
        return result, [json.loads(line) for line in calls.read_text().splitlines()]

    def test_older_rerun_does_not_publish(self):
        result, calls = self.publish("behind")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(calls), 2)

    def test_diverged_history_does_not_publish(self):
        result, calls = self.publish("diverged")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(calls), 2)

    def test_existing_release_uploads_checksum_last(self):
        result, calls = self.publish()
        self.assertEqual(result.returncode, 0, result.stderr)
        uploads = [call for call in calls if call[:2] == ["release", "upload"]]
        self.assertEqual(len(uploads), len(downloads.ASSETS) + 1)
        self.assertTrue(uploads[-1][3].endswith("/SHA256SUMS"))

    def test_new_release_uses_requested_commit_and_repairs_existing_tag(self):
        result, calls = self.publish(release="404")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[1][:3], ["release", "create", "development"])
        self.assertEqual(calls[1][calls[1].index("--target") + 1], COMMIT)
        self.assertEqual(calls[2][:3], ["api", "--method", "PATCH"])
        self.assertEqual(len(calls), 3)

    def test_permission_error_does_not_create_release(self):
        result, calls = self.publish(release="403")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(calls), 1)


if __name__ == "__main__":
    unittest.main()
