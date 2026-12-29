"""Generate or check GenJey Studio's third-party notices from locked Cargo sources."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "docs/THIRD_PARTY_NOTICES.txt"
HEADER = """GenJey Studio | third-party inventory
Covers all public crates in Cargo.lock, including build tools and target-specific dependencies.
The combined application is distributed under GPL-3.0-only. See LICENSE and NOTICE.
Original demo signals and the original SVG identity retain the MIT grant in LICENSES/MIT.txt.
The two codec fixtures in tests/fixtures/audio are CC0-1.0.

Shared system components on Ubuntu 26.04, outside the application archive
Qt 6.10.2 Core, Gui, Qml, Quick, Controls, Test and SVG support are loaded dynamically.
This build uses the system Qt libraries under LGPLv3. Compatible replacements are allowed.
See LICENSES/LGPL-3.0-only.txt, LICENSE and the copyright files in /usr/share/doc/libqt6*/.
JACK or PipeWire and ALSA libasound2t64 (LGPL-2.1-or-later) come from the system.
ALSA SDK headers are used at build time. See docs/licenses/ALSA-1.2.15.3.txt.
FFmpeg and pw-play run as separate programs. No FFmpeg library is linked or bundled.
Ubuntu reference build: /usr/bin/ffmpeg 8.0.1-3ubuntu2 with --enable-gpl. Importing MP3
and FLAC uses fd. Pitch and time changes use the rubberband filter.
https://ffmpeg.org/legal.html and https://ffmpeg.org/ffmpeg-protocols.html#fd
See tests/fixtures/audio/README.md for the synthetic MP3 fixtures made with libmp3lame.
For system packages consult /usr/share/doc/<package>/copyright on the target machine.
"""

# The crates below omit license texts. Do not silently reuse these files for a new version.
UPSTREAM = {
    ("codespan-reporting", "0.11.1"): ("codespan-0.11.1-APACHE", "Apache-2.0"),
    ("midly", "0.5.3"): ("midly-0.5.3-UNLICENSE", "Unlicense"),
    **{(name, "0.10.0"): ("cxxqt-0.10.0-APACHE", "Apache-2.0") for name in (
        "cxx-qt", "cxx-qt-build", "cxx-qt-gen", "cxx-qt-lib", "cxx-qt-macro", "qt-build-utils"
    )},
}


def is_notice(name):
    return name.split("/")[0].upper().startswith(
        ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "AUTHORS", "NOTICE", "UNLICENSE")
    )


def read_package(package):
    """Use a Cargo-verified crate archive, or the checked release's vendored files."""
    stem = f'{package["name"]}-{package["version"]}'
    checksum = package["checksum"]
    directory = ROOT / "vendor" / stem
    if (ROOT / "SOURCE_REVISION").is_file():
        checks = json.loads((directory / ".cargo-checksum.json").read_text())
        if checks["package"] != checksum:
            raise ValueError(f"{stem}: vendor checksum differs from Cargo.lock")
        files = {}
        for name, digest in checks["files"].items():
            if name == "Cargo.toml" or is_notice(name):
                data = (directory / name).read_bytes()
                if hashlib.sha256(data).hexdigest() != digest:
                    raise ValueError(f"{stem}: modified {name}")
                files[name] = data
        return files

    local = ROOT / ".tools/cargo"
    default = local if local.is_dir() else Path.home() / ".cargo"
    home = Path(os.environ.get("CARGO_HOME", default)).expanduser()
    for archive in sorted((home / "registry/cache").glob(f"*/{stem}.crate")):
        if hashlib.sha256(archive.read_bytes()).hexdigest() != checksum:
            continue
        with tarfile.open(archive) as tar:
            files = {}
            for entry in tar:
                if entry.isfile() and entry.name.startswith(stem + "/"):
                    name = entry.name[len(stem) + 1:]
                    if name == "Cargo.toml" or is_notice(name):
                        files[name] = tar.extractfile(entry).read()
            return files
    raise ValueError(f"{stem}: no verified archive. Run cargo fetch --locked with the same CARGO_HOME.")


def entry(package, manifest):
    # Explicit public fields only. Cargo metadata includes local paths.
    return {"name": package["name"], "version": package["version"],
            "source": package.get("source"), "checksum": package.get("checksum"),
            "license": manifest.get("license"), "repository": manifest.get("repository")}


def generate(workspace):
    # The resolved graph can omit optional tools which are still in Cargo.lock.
    packages = []
    parts = [HEADER]
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    for package in lock["package"]:
        name, version = package["name"], package["version"]
        if "source" not in package:
            packages.append(entry(package, workspace[name, version]))
            continue
        files = read_package(package)
        manifest = tomllib.loads(files.pop("Cargo.toml").decode())["package"]
        if (manifest["name"], manifest["version"]) != (name, version):
            raise ValueError(f"Unexpected manifest for {name} {version}")
        packages.append(entry(package, manifest))
        parts.append(f'\n--- {name} {version} | {manifest.get("license","SEE LICENSE FILE")} | {manifest.get("repository","")} ---\n')
        if not files:
            if (name, version) not in UPSTREAM:
                raise ValueError(f"License text missing: {name} {version}")
            key, option = UPSTREAM[name, version]
            parts.append(f"Upstream archive omits license text. Versioned upstream LICENSE supplied under the {option} option.\n"
                         + (ROOT / "docs/licenses/upstream" / f"{key}.txt").read_text())
        for path, data in sorted(files.items()):
            parts.append("\n" + path + "\n" + data.decode().replace("\r\n", "\n"))
    return "\n".join(parts), packages


def check_workspace():
    cargo = shutil.which("cargo") or ROOT / ".tools/rust/bin/cargo"
    metadata = json.loads(subprocess.check_output(
        [cargo, "metadata", "--locked", "--format-version", "1", "--no-deps"], cwd=ROOT
    ))
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]
    for package in metadata["packages"]:
        if package["license"] != "GPL-3.0-only" or package["version"] != workspace["version"]:
            raise ValueError(f'Check version and license of {package["name"]}')
    # Preserve the verbatim license and legacy attribution even during notice regeneration.
    for path, digest in {
        "LICENSE": "3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986",
        "LICENSES/MIT.txt": "f73205ee8ec5974bac2596cb7f3a30c4e494b424c18edb99eabd566f53e4b81d",
        "LICENSES/LGPL-3.0-only.txt": "e3a994d82e644b03a792a930f574002658412f62407f5fee083f2555c5f23118",
    }.items():
        if hashlib.sha256((ROOT / path).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected license text in {path}")
    rust_library = ROOT / "LICENSES/rust-1.99.0-library.html.gz"
    with gzip.open(rust_library, "rb") as notices:
        if hashlib.file_digest(notices, "sha256").hexdigest() != "5647be074c8edf7339fd863055923a8fc80bc5610a8d4661ec3b767b9d392c27":
            raise ValueError("Check Rust 1.99.0 library notices against the official toolchain")
    return {(p["name"], p["version"]): p for p in metadata["packages"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail on drift without rewriting files")
    parser.add_argument("--inventory", action="store_true", help="print the complete locked inventory as JSON")
    args = parser.parse_args()
    workspace = check_workspace()
    text, packages = generate(workspace)
    if args.check or args.inventory:
        if OUT.read_text() != text:
            raise SystemExit("Stale third-party notices. Run python3 scripts/licenses.py and review the diff.")
    else:
        OUT.write_text(text)
    count = len(packages) - len(workspace)
    print(f"{len(workspace)} workspace packages under GPL-3.0-only.", file=sys.stderr)
    print(f"{count} locked third-party packages verified.", file=sys.stderr)
    if args.inventory:
        print(json.dumps({"scope": "Cargo.lock", "packages": packages}, indent=2))


if __name__ == "__main__":
    main()
