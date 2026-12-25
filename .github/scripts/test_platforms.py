#!/usr/bin/env python3
"""Автотесты .github/scripts/platforms.py (stdlib, без сети).

Запуск: python3 .github/scripts/test_platforms.py
"""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
SCRIPT = SCRIPT_DIR / "platforms.py"
ROOT = SCRIPT_DIR.parent.parent

EXPECTED_KEYS = [
    "win-x64",
    "win-arm64",
    "linux-x64",
    "linux-musl-x64",
    "linux-arm64",
    "osx-arm64",
    "osx-x64",
]


def run_script(script: pathlib.Path, *args: str) -> subprocess.CompletedProcess[bytes]:
    env = dict(os.environ)
    # Одинаковый UTF-8 для stdout/stderr на всех ОС (включая Windows).
    env["PYTHONUTF8"] = "1"
    return subprocess.run(
        [sys.executable, str(script), *args],
        capture_output=True,
        check=False,
        env=env,
    )


def valid_manifest(file: str = "platform-test.v8fb") -> dict:
    return {
        "version": 1,
        "bundles": [
            {
                "file": file,
                "sha256": "a" * 64,
                "size": 1,
                "platform_range": ">=8.3.20,<8.3.28",
            }
        ],
    }


class TempRepo:
    """Временная копия структуры репозитория: platforms.py читает пути от __file__."""

    def __init__(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self._tmp.name)
        (self.root / ".github" / "scripts").mkdir(parents=True)
        self.script = self.root / ".github" / "scripts" / "platforms.py"
        shutil.copy2(SCRIPT, self.script)
        shutil.copy2(SCRIPT_DIR.parent / "platforms.json", self.root / ".github" / "platforms.json")
        shutil.copy2(ROOT / "bundles.json", self.root / "bundles.json")

    def cleanup(self) -> None:
        self._tmp.cleanup()


class MatrixTest(unittest.TestCase):
    def test_matrix_is_valid(self) -> None:
        result = run_script(SCRIPT, "matrix")
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stderr, b"")
        self.assertNotIn(b"\r", result.stdout)
        self.assertTrue(result.stdout.endswith(b"\n"))
        matrix = json.loads(result.stdout.decode("utf-8"))
        self.assertIsInstance(matrix, list)
        self.assertEqual(len(matrix), 7)
        self.assertEqual([item["key"] for item in matrix], EXPECTED_KEYS)
        self.assertEqual(len({item["key"] for item in matrix}), 7)
        self.assertEqual(len({item["target"] for item in matrix}), 7)
        for index, item in enumerate(matrix):
            for field in ("key", "runner", "target", "archive", "raw"):
                self.assertIn(field, item, f"matrix[{index}]")
                self.assertIsInstance(item[field], str, f"matrix[{index}].{field}")
            self.assertTrue(item["key"], f"matrix[{index}].key")
            self.assertTrue(item["runner"], f"matrix[{index}].runner")
            self.assertTrue(item["target"], f"matrix[{index}].target")
            self.assertIn(item["archive"], ("zip", "tar.gz"))
            self.assertIn(item["raw"], ("", ".exe"))
            if "alpine" in item:
                self.assertIsInstance(item["alpine"], bool)
        with open(SCRIPT_DIR.parent / "platforms.json", encoding="utf-8") as fh:
            self.assertEqual(matrix, json.load(fh))


class NamesTest(unittest.TestCase):
    def test_names_0_1_0(self) -> None:
        result = run_script(SCRIPT, "names", "0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(result.stderr, b"")
        self.assertNotIn(b"\r", result.stdout)
        self.assertTrue(result.stdout.endswith(b"\n"))
        lines = result.stdout.decode("utf-8").splitlines()
        expected = []
        for key, raw_ext, archive_ext in (
            ("win-x64", ".exe", "zip"),
            ("win-arm64", ".exe", "zip"),
            ("linux-x64", "", "tar.gz"),
            ("linux-musl-x64", "", "tar.gz"),
            ("linux-arm64", "", "tar.gz"),
            ("osx-arm64", "", "tar.gz"),
            ("osx-x64", "", "tar.gz"),
        ):
            base = f"onec-form-tool-0.1.0-{key}"
            archive = f"{base}.{archive_ext}"
            raw = f"{base}{raw_ext}"
            expected.extend([archive, f"{archive}.sha256", raw, f"{raw}.sha256"])
        expected.extend(
            [
                "bundles.json",
                "bundles.json.sha256",
                "platform-range-8.3.20-8.3.27.v8fb",
                "platform-range-8.3.20-8.3.27.v8fb.sha256",
                "platform-8.5.4.v8fb",
                "platform-8.5.4.v8fb.sha256",
                "platform-8.5.1.v8fb",
                "platform-8.5.1.v8fb.sha256",
            ]
        )
        self.assertEqual(len(expected), 36)
        self.assertEqual(len(set(expected)), 36)
        self.assertEqual(lines, expected)
        self.assertEqual(len(set(lines)), 36)


class TempRepoBundlesTest(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = TempRepo()
        self.addCleanup(self.repo.cleanup)

    def write_manifest(self, manifest: object) -> None:
        text = manifest if isinstance(manifest, str) else json.dumps(manifest)
        (self.repo.root / "bundles.json").write_text(text, encoding="utf-8", newline="\n")

    def assert_rejected(self, needle: str | None = None) -> None:
        result = run_script(self.repo.script, "names", "0.1.0")
        stderr = result.stderr.decode("utf-8", "replace")
        self.assertNotEqual(
            result.returncode, 0, f"expected failure, stdout={result.stdout!r}"
        )
        self.assertEqual(result.stdout, b"")
        if needle is not None:
            self.assertIn(needle, stderr)

    def test_copy_is_valid_and_uses_manifest(self) -> None:
        result = run_script(self.repo.script, "names", "0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        self.assertEqual(len(result.stdout.splitlines()), 36)
        self.write_manifest(valid_manifest("custom.v8fb"))
        result = run_script(self.repo.script, "names", "0.1.0")
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        lines = result.stdout.decode("utf-8").splitlines()
        self.assertEqual(len(lines), 32)
        self.assertEqual(
            lines[-4:],
            [
                "bundles.json",
                "bundles.json.sha256",
                "custom.v8fb",
                "custom.v8fb.sha256",
            ],
        )

    def test_broken_json(self) -> None:
        self.write_manifest("{not json")
        self.assert_rejected()

    def test_missing_bundles_json(self) -> None:
        (self.repo.root / "bundles.json").unlink()
        self.assert_rejected("bundles.json")

    def test_missing_platforms_json(self) -> None:
        (self.repo.root / ".github" / "platforms.json").unlink()
        result = run_script(self.repo.script, "matrix")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "platforms.json", result.stderr.decode("utf-8", "replace")
        )

    def test_broken_platforms_json(self) -> None:
        (self.repo.root / ".github" / "platforms.json").write_text(
            "{not json", encoding="utf-8", newline="\n"
        )
        result = run_script(self.repo.script, "matrix")
        self.assertNotEqual(result.returncode, 0)

    def test_bad_version_field(self) -> None:
        self.write_manifest({"version": 2, "bundles": valid_manifest()["bundles"]})
        self.assert_rejected("version = 1")

    def test_empty_bundles(self) -> None:
        self.write_manifest({"version": 1, "bundles": []})
        self.assert_rejected("пустой")

    def test_non_object_entry(self) -> None:
        self.write_manifest({"version": 1, "bundles": ["x"]})
        self.assert_rejected("не объект")

    def test_duplicate_file(self) -> None:
        entry = valid_manifest()["bundles"][0]
        self.write_manifest({"version": 1, "bundles": [entry, dict(entry)]})
        self.assert_rejected("дубль file")

    def test_bad_file_names(self) -> None:
        cases = [
            ("../evil.v8fb", "недопустимое имя"),
            ("sub/x.v8fb", "недопустимое имя"),
            ("x.v8fb.sha256", "недопустимое имя"),
            ("bundles.json", "недопустимое имя"),
            (".", "пуст или не строка"),
            ("", "пуст или не строка"),
        ]
        for file, needle in cases:
            with self.subTest(file=file):
                self.write_manifest(valid_manifest(file))
                self.assert_rejected(needle)

    def test_bad_sha(self) -> None:
        for sha in ("abc", "A" * 64, "g" * 64, "a" * 63, 123):
            with self.subTest(sha=sha):
                manifest = valid_manifest()
                manifest["bundles"][0]["sha256"] = sha
                self.write_manifest(manifest)
                self.assert_rejected("sha256")

    def test_bad_size(self) -> None:
        for size in (0, -1, True, "1", 1.5):
            with self.subTest(size=size):
                manifest = valid_manifest()
                manifest["bundles"][0]["size"] = size
                self.write_manifest(manifest)
                self.assert_rejected("size")

    def test_bad_platform_range(self) -> None:
        manifest = valid_manifest()
        manifest["bundles"][0]["platform_range"] = "   "
        self.write_manifest(manifest)
        self.assert_rejected("platform_range")

    def test_bad_version_argument(self) -> None:
        for version in ("../0.1.0", "0/1/0", ""):
            with self.subTest(version=version):
                result = run_script(self.repo.script, "names", version)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(
                    "недопустимая версия",
                    result.stderr.decode("utf-8", "replace"),
                )

    def test_usage_errors(self) -> None:
        cases = [
            ((), "usage: platforms.py matrix | names <version>"),
            (("names",), "usage: platforms.py names <version>"),
            (("unknown",), "unknown command: unknown"),
        ]
        for args, needle in cases:
            with self.subTest(args=args):
                result = run_script(self.repo.script, *args)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(needle, result.stderr.decode("utf-8", "replace"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
