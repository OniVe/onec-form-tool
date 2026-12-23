#!/usr/bin/env python3
"""Единый источник списка CI-платформ (.github/platforms.json) и data-ассетов релиза.

Использование:
  platforms.py matrix          — JSON-массив для strategy.matrix (job platforms)
  platforms.py names <версия>  — имена ассетов релиза, по одному в строке:
                                 для каждой платформы архив, архив.sha256,
                                 сырой бинарник, бинарник.sha256;
                                 затем data-ассеты из корня репозитория:
                                 bundles.json, bundles.json.sha256 и для каждой
                                 записи манифеста <file>, <file>.sha256
"""

import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
DATA = json.loads((ROOT / ".github" / "platforms.json").read_text(encoding="utf-8"))
BUNDLES = ROOT / "bundles.json"
PROJECT = "onec-form-tool"
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


def data_asset_names() -> list[str]:
    manifest = json.loads(BUNDLES.read_text(encoding="utf-8"))
    if not isinstance(manifest, dict) or manifest.get("version") != 1:
        raise SystemExit("bundles.json: ожидается объект с version = 1")
    bundles = manifest.get("bundles")
    if not isinstance(bundles, list) or not bundles:
        raise SystemExit("bundles.json: пустой или отсутствующий список bundles")
    names = ["bundles.json", "bundles.json.sha256"]
    seen_files: set[str] = set()
    for i, entry in enumerate(bundles):
        if not isinstance(entry, dict):
            raise SystemExit(f"bundles.json: bundles[{i}] не объект")
        file = entry.get("file")
        if not isinstance(file, str) or not file or file in (".", ".."):
            raise SystemExit(f"bundles.json: bundles[{i}].file пуст или не строка")
        if "/" in file or "\\" in file or file.endswith(".sha256") or file == "bundles.json":
            raise SystemExit(f"bundles.json: недопустимое имя файла '{file}'")
        if file in seen_files:
            raise SystemExit(f"bundles.json: дубль file '{file}'")
        seen_files.add(file)
        sha = entry.get("sha256")
        if not isinstance(sha, str) or not SHA256_RE.match(sha):
            raise SystemExit(f"bundles.json: bundles[{i}].sha256 не sha256 hex")
        size = entry.get("size")
        if not isinstance(size, int) or isinstance(size, bool) or size <= 0:
            raise SystemExit(f"bundles.json: bundles[{i}].size не положительное целое")
        platform_range = entry.get("platform_range")
        if not isinstance(platform_range, str) or not platform_range.strip():
            raise SystemExit(f"bundles.json: bundles[{i}].platform_range пуст")
        names.append(file)
        names.append(f"{file}.sha256")
    if len(names) != len(set(names)):
        raise SystemExit("bundles.json: имена data-ассетов дублируются")
    return names


def asset_names(version: str) -> list[str]:
    if not version or "/" in version or "\\" in version:
        raise SystemExit(f"недопустимая версия: '{version}'")
    names: list[str] = []
    for platform in DATA:
        base = f"{PROJECT}-{version}-{platform['key']}"
        raw = f"{base}{platform['raw']}"
        archive = f"{base}.{platform['archive']}"
        names.extend([archive, f"{archive}.sha256", raw, f"{raw}.sha256"])
    names.extend(data_asset_names())
    duplicates = sorted({name for name in names if names.count(name) > 1})
    if duplicates:
        raise SystemExit(f"дублирующиеся имена ассетов: {', '.join(duplicates)}")
    return names


def main() -> None:
    sys.stdout.reconfigure(newline="\n")
    if len(sys.argv) < 2:
        raise SystemExit("usage: platforms.py matrix | names <version>")
    command = sys.argv[1]
    if command == "matrix":
        print(json.dumps(DATA, separators=(",", ":")))
    elif command == "names":
        if len(sys.argv) < 3:
            raise SystemExit("usage: platforms.py names <version>")
        for name in asset_names(sys.argv[2]):
            print(name)
    else:
        raise SystemExit(f"unknown command: {command}")


if __name__ == "__main__":
    main()
