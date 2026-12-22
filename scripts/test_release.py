import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

import release

CHANGELOG = """# Changelog

## [Unreleased]

- next

## [0.1.1] - 2027-01-02

### Fixed

- one

## [0.1.0]

- first
"""


def package(name, version, publish=None):
    return {"id": name, "name": name, "version": version, "publish": publish}


class VersionTests(unittest.TestCase):
    MEMBERS = ["a", "b", "test-only"]

    def test_unpublished_crates_do_not_count(self):
        packages = [package("a", "0.1.0"), package("b", "0.1.0"), package("test-only", "0.0.0", [])]
        self.assertEqual(release.common_version(packages, self.MEMBERS, "v0.1.0"), "0.1.0")

    def test_other_tag_or_mixed_versions_fail(self):
        packages = [package("a", "0.1.0"), package("b", "0.1.0")]
        for tag in ("0.1.0", "v0.1.1", "v0.1.0-rc1"):
            with self.assertRaises(SystemExit):
                release.common_version(packages, self.MEMBERS, tag)
        with self.assertRaises(SystemExit):
            release.common_version([package("a", "0.1.0"), package("b", "0.1.1")], self.MEMBERS)


class NotesTests(unittest.TestCase):
    def test_section(self):
        self.assertEqual(release.changelog_section(CHANGELOG, "0.1.1"), "### Fixed\n\n- one\n")
        self.assertEqual(release.changelog_section(CHANGELOG, "0.1.0"), "- first\n")

    def test_missing_section(self):
        # a dot is not a wildcard
        for version in ("0.2.0", "0.1", "0.1x1"):
            with self.assertRaises(SystemExit):
                release.changelog_section(CHANGELOG, version)
        self.assertEqual(release.changelog_section(CHANGELOG, "0.2.0", draft=True), "- next\n")


class ArchiveTests(unittest.TestCase):
    FILES = [(b"binary", "rawbridge", True), (b"text", "LICENSE", False)]

    def test_tar_modes(self):
        with tempfile.TemporaryDirectory() as out:
            path = release.write_archive(out, "x-1", self.FILES, windows=False)
            self.assertEqual([p.name for p in Path(out).iterdir()], ["x-1.tar.gz"])
            with tarfile.open(path) as t:
                modes = {m.name: (m.mode, m.uid) for m in t.getmembers()}
        self.assertEqual(modes, {"x-1/rawbridge": (0o755, 0), "x-1/LICENSE": (0o644, 0)})

    def test_zip(self):
        with tempfile.TemporaryDirectory() as out:
            path = release.write_archive(out, "x-1", self.FILES, windows=True)
            with zipfile.ZipFile(path) as z:
                self.assertEqual(z.read("x-1/rawbridge"), b"binary")


class LicenceTests(unittest.TestCase):
    def test_equal_texts_are_written_once(self):
        with tempfile.TemporaryDirectory() as root:
            packages = []
            for name in ("one", "two", "none"):
                d = Path(root) / name
                d.mkdir()
                if name != "none":
                    (d / "LICENSE-MIT").write_text("MIT text\n")
                packages.append({"name": name, "version": "1.0.0", "license": "MIT",
                                 "manifest_path": str(d / "Cargo.toml")})
            text = release.third_party_licences(packages)
        self.assertEqual(text.count("MIT text"), 1)
        self.assertIn("one 1.0.0: LICENSE-MIT\ntwo 1.0.0: LICENSE-MIT\n", text)
        self.assertIn("none 1.0.0: MIT  (no licence file in the package)", text)


if __name__ == "__main__":
    unittest.main()
