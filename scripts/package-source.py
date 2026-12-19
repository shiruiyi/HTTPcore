#!/usr/bin/env python3
"""Create the clean HTTPcore source archive.

Only an explicit allow-list is copied. Runtime data, shared files, debug/test
directories, logs, private keys and Android signing files are never included.
"""
from __future__ import annotations

import argparse
import re
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

ROOT_FILES = [
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "build.ps1",
    "rust-toolchain.toml",
    "LICENSE",
    "README.md",
    "RELEASE.md",
    "AGENTS.md",
    ".gitignore",
    ".cargo/config.toml",
]

ROOT_DIRS = ["assets", "docs", "frp", "nginx", "installer"]

ANDROID_FILES = [
    "build.gradle.kts",
    "gradle.properties",
    "settings.gradle.kts",
    "keystore.properties.example",
    "app/build.gradle.kts",
    "app/proguard-rules.pro",
]

SCRIPTS = [
    "build-android.ps1",
    "new-codesign-cert.ps1",
    "sign-windows.ps1",
    "package-source.py",
    "make-icons.py",
    "setup-android.ps1",
    "test-api.ps1",
    "test-server-v1.9.py",
    "test-v1.19-e2e.py",
    "test-remote-e2e.py",
    "test-tls.py",
    "test-archive-stream.py",
    "test-cancel-v1.11.py",
    "test-verify-v1.11.3.py",
    "smoke-acme.py",
    "bench-transfer.py",
]

# Development-only probe binaries that are not needed to build or run the app.
EXCLUDED_SRC_BIN = {
    "mdns_probe.rs",
    "mf_probe.rs",
    "reveal_probe.rs",
    "video_probe.rs",
}

FORBIDDEN_DIRS = {
    "data",
    "share",
    ".dsh",
    "dist",
    "target",
    "_probe",
    "_probe_test",
    "_shots",
    "_ui_check",
    "_relcheck",
    "_test2",
    "_test_dynamic",
    "_test_dynamic2",
    "_test_search",
    "build",
    ".gradle",
    ".kotlin",
    "stage",
    "__pycache__",
}

FORBIDDEN_NAMES = {
    "httpcore.jks",
    "keystore.properties",
    "local.properties",
    "config.json",
    "httpcore.db",
    "server-key.pem",
    "server-cert.pem",
}


def read_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        raise SystemExit("cannot read version from Cargo.toml")
    return match.group(1)


def rel_files(directory: Path) -> list[Path]:
    if not directory.is_dir():
        return []
    return sorted(p for p in directory.rglob("*") if p.is_file())


def collect() -> list[Path]:
    selected: list[Path] = []

    for name in ROOT_FILES:
        path = ROOT / name
        if not path.is_file():
            raise SystemExit(f"missing required file: {name}")
        selected.append(path)

    for dirname in ROOT_DIRS:
        for path in rel_files(ROOT / dirname):
            rel = path.relative_to(ROOT)
            # docs/ only needs the Markdown documents, not historical screenshots.
            if dirname == "docs" and path.suffix.lower() != ".md":
                continue
            selected.append(path)

    for name in ANDROID_FILES:
        path = ROOT / "android" / name
        if not path.is_file():
            raise SystemExit(f"missing required file: android/{name}")
        selected.append(path)

    for path in rel_files(ROOT / "android" / "app" / "src"):
        selected.append(path)

    for path in rel_files(ROOT / "src"):
        rel = path.relative_to(ROOT)
        if rel.parts[:2] == ("src", "bin") and path.name in EXCLUDED_SRC_BIN:
            continue
        selected.append(path)

    for name in SCRIPTS:
        path = ROOT / "scripts" / name
        if not path.is_file():
            raise SystemExit(f"missing required file: scripts/{name}")
        selected.append(path)

    # Defense in depth: reject anything that looks like personal/runtime data.
    checked: list[Path] = []
    for path in selected:
        rel = path.relative_to(ROOT)
        parent_parts = set(rel.parts[:-1])
        # Skip known output / staging directories instead of failing on them.
        if parent_parts & FORBIDDEN_DIRS:
            continue
        if path.name in FORBIDDEN_NAMES:
            raise SystemExit(f"refusing to package private file: {rel}")
        if path.suffix.lower() in {".jks", ".keystore", ".pfx", ".p12", ".pvk", ".log", ".pem", ".key", ".db"}:
            raise SystemExit(f"refusing to package private file type: {rel}")
        checked.append(path)

    return sorted(set(checked))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        type=Path,
        default=None,
        help="output zip (default: dist/HTTPcore-<version>-source.zip)",
    )
    args = parser.parse_args()

    version = read_version()
    archive = args.output or ROOT / "dist" / f"HTTPcore-{version}-source.zip"
    if not archive.is_absolute():
        archive = ROOT / archive
    archive.parent.mkdir(parents=True, exist_ok=True)

    files = collect()
    prefix = f"HTTPcore-{version}/"
    with zipfile.ZipFile(
        archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9
    ) as zf:
        for path in files:
            zf.write(path, prefix + path.relative_to(ROOT).as_posix())

    # Final guard on the generated archive name list.
    with zipfile.ZipFile(archive) as zf:
        names = zf.namelist()
        bad = [
            n
            for n in names
            if any(
                part in FORBIDDEN_DIRS
                for part in Path(n.removeprefix(prefix)).parts[:-1]
            )
            or Path(n).name in FORBIDDEN_NAMES
            or Path(n).suffix.lower() in {".jks", ".keystore", ".pfx", ".p12", ".pvk", ".log", ".pem", ".key", ".db"}
        ]
        if bad:
            archive.unlink(missing_ok=True)
            raise SystemExit("archive contains forbidden entries: " + ", ".join(bad[:10]))

    print(f"[ok] {archive}")
    print(f"[ok] {len(names)} files, {archive.stat().st_size / 1024 / 1024:.1f} MiB")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except BrokenPipeError:
        sys.exit(0)
