"""Prepare a public Git snapshot or build GenJey Studio release files locally. No upload."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def output(*args, cwd=ROOT, env=None):
    return subprocess.check_output(args, cwd=cwd, env=env, text=True).strip()


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def export_tree(tmp, revision, public_git):
    # Only the committed tree is eligible. Git applies .gitattributes export-ignore.
    source = tmp / "source"
    source.mkdir()
    paths = ["."] if public_git else [".", ":(exclude).github"]
    with subprocess.Popen(["git", "archive", "--format=tar", revision, "--", *paths], cwd=ROOT,
                          stdout=subprocess.PIPE) as archive:
        subprocess.run(["tar", "-xf", "-"], cwd=source, stdin=archive.stdout, check=True)
        require(archive.wait() == 0, "git archive failed")
    for path in [".git", ".tools", "projects", "target", "dist", "vendor", ".env", "AGENTS.md",
                 "maintenance-archive", "audio-prepared", "demo-generated", "studio-project",
                 "docs/adr", "docs/contracts", "scripts/cache-index.py",
                 "docs/coordination", "docs/validation", "docs/maintenance",
                 "docs/product/ARCHITECTURE_REFERENCE.pdf", "docs/product/PROJECT_SPEC.md"]:
        require(not os.path.lexists(source / path), f"Unexpected private or generated path: {path}")
    require((source / "apps/desktop/qml").resolve() == source / "ui/qml", "Missing QML symlink")
    # Check first-party files before adding vendor sources or creating a Git repository.
    for path in source.rglob("*"):
        if path.is_symlink():
            require(path.resolve().is_relative_to(source), f"External symlink: {path.relative_to(source)}")
        elif path.is_file():
            require(os.fsencode(Path.home()) + b"/" not in path.read_bytes(),
                    f"Personal home in source: {path.relative_to(source)}")
    return source


def public_bundle(source, tmp, destination, version, epoch):
    # Create one root commit from the filtered tree. Never copy .git, local
    # identity, remote configuration, hooks, user filters or historical tags.
    name = f"genjey-studio-v{version}.bundle"
    require(not os.path.lexists(destination / name), f"Already exists: {name}")
    bundle = tmp / name
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    for role in ("AUTHOR", "COMMITTER"):
        env[f"GIT_{role}_NAME"] = "GenJey Studio contributors"
        env[f"GIT_{role}_EMAIL"] = "genjey-studio@localhost"
        env[f"GIT_{role}_DATE"] = f"@{epoch} +0000"

    def git(*args):
        return output("git", *args, cwd=source, env=env)

    git("init", "--quiet", "--template=", "--initial-branch=main")
    git("add", "--force", "--all")
    git("commit", "--quiet", "-m", f"GenJey Studio {version} stable")
    git("tag", f"v{version}")
    git("bundle", "create", str(bundle), "HEAD", "refs/heads/main", f"refs/tags/v{version}")
    git("bundle", "verify", str(bundle))
    with bundle.open("rb") as src, (destination / name).open("xb") as dst:
        shutil.copyfileobj(src, dst)
    print(f"Public Git snapshot {git('rev-parse', 'HEAD')} in {destination / name}")


def add_dependencies(source, revision):
    (source / "SOURCE_REVISION").write_text(revision + "\n")
    # Cargo runs in the export, so the resulting replacement directory is relative.
    vendor = output("cargo", "vendor", "--locked", "--versioned-dirs", "vendor", cwd=source)
    require(tomllib.loads(vendor)["source"]["vendored-sources"]["directory"] == "vendor",
            "The Cargo vendor configuration must be relocatable")
    with (source / ".cargo/config.toml").open("a") as config:
        config.write("\n" + vendor + "\n")


def package_files(tree, env, tmp, version, verify):
    if verify:
        for profile in ("core", "desktop-offscreen"):
            args = ["cargo", "xtask", "verify", "--profile", profile]
            if profile == "desktop-offscreen":
                args.append("--release")
            subprocess.run(args, cwd=tree, env=env, check=True)
    subprocess.run(["cargo", "xtask", "package", "--target", "ubuntu"], cwd=tree, env=env, check=True)
    deb = tree / "dist" / f"genjey-studio_{version}_amd64.deb"
    require(output("dpkg-deb", "--field", deb, "Package") == "genjey-studio", "Incorrect package name")
    require(output("dpkg-deb", "--field", deb, "Version") == version, "Incorrect .deb version")
    homepage = output("dpkg-deb", "--field", deb, "Homepage")
    require(f"Homepage: {homepage}" in (tree / "packaging/ubuntu/control").read_text().splitlines(),
            "Incorrect Homepage")
    installed = tmp / "installed"
    subprocess.run(["dpkg-deb", "--extract", deb, installed], check=True)
    app_id = "io.github.ogensec.genjeystudio"
    share = installed / "usr/share"
    launcher = installed / "usr/bin/genjey-studio"
    alias = launcher.with_name("studio")
    require(alias.is_symlink() and alias.resolve() == launcher, "Incorrect compatibility command")
    require(output(launcher, "--version", env=env).startswith(f"GenJey Studio {version} "),
            "The Ubuntu launcher did not start the packaged executable")
    require(digest(share / "icons/hicolor/scalable/apps" / f"{app_id}.svg") ==
            digest(tree / "ui/qml/brand/genjey.svg"), "Incorrect application icon")
    subprocess.run(["desktop-file-validate", share / "applications" / f"{app_id}.desktop"], check=True)
    subprocess.run(["appstreamcli", "validate-tree", "--no-net", installed], check=True)
    docs = installed / "usr/share/doc/genjey-studio"
    for src, dst in [("LICENSE", "LICENSE"), ("NOTICE", "NOTICE"),
                     ("packaging/ubuntu/README.md", "README.md"),
                     ("packaging/ubuntu/copyright", "copyright"),
                     ("docs/THIRD_PARTY_NOTICES.txt", "THIRD_PARTY_NOTICES.txt"),
                     ("docs/licenses/ALSA-1.2.15.3.txt", "ALSA-1.2.15.3.txt")]:
        require(digest(tree / src) == digest(docs / dst), f"Incorrect {dst}")
    for path in (tree / "LICENSES").iterdir():
        require(digest(path) == digest(docs / "LICENSES" / path.name), f"Incorrect {path.name}")
    packages = json.loads((docs / "cargo-metadata.json").read_text())["packages"]
    lock = tomllib.loads((tree / "Cargo.lock").read_text())["package"]
    keys = ("name", "version", "source", "checksum")
    require([[p.get(k) for k in keys] for p in packages] == [[p.get(k) for k in keys] for p in lock],
            "Incomplete Cargo inventory")
    for exe in ("studio-desktop", "studio-render"):
        binary = installed / "usr/bin" / exe
        require(subprocess.check_output([binary, "--license"], env=env) == (tree / "LICENSE").read_bytes(),
                f"Incorrect license in {exe}")
        require(version in output(binary, "--version", env=env), f"Incorrect version in {exe}")
    for path in installed.rglob("*"):
        if path.is_file():
            data = path.read_bytes()
            for token in [b"/home/", os.fsencode(ROOT), os.fsencode(tmp)]:
                require(token not in data, f"Build path in package: {path.relative_to(installed)}")
    if "@localhost" in output("dpkg-deb", "--field", deb, "Maintainer"):
        print("Local Maintainer only. Set GENJEY_MAINTAINER_EMAIL for a public binary package.")
    return deb


def build(tmp, revision, args):
    source = export_tree(tmp, revision, args.public_bundle)
    version = tomllib.loads((source / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    epoch = output("git", "show", "-s", "--format=%ct", revision)
    args.output.mkdir(parents=True, exist_ok=True)
    if args.public_bundle:
        public_bundle(source, tmp, args.output, version, epoch)
        return
    name = f"genjey-studio-{version}"
    source = source.rename(tmp / name)
    archive = tmp / f"{name}-source.tar.xz"
    checksums = tmp / f"{name}.sha256"
    files = [archive]
    for filename in [archive.name, checksums.name, f"genjey-studio_{version}_amd64.deb"]:
        require(not os.path.lexists(args.output / filename), f"Already exists: {filename}")
    add_dependencies(source, revision)
    # Normalize filenames, times, owners and modes. No Git history or registry cache.
    subprocess.run(["tar", "--sort=name", f"--mtime=@{epoch}", "--owner=0", "--group=0",
                    "--numeric-owner", "--mode=u+rwX,go+rX,go-w", "-cJf", archive, name],
                   check=True, cwd=tmp, env={**os.environ, "XZ_OPT": "-3 -T1"})
    # Build the actual archive with a fresh Cargo home and no registry access.
    extracted = tmp / "extracted"
    extracted.mkdir()
    subprocess.run(["tar", "-xJf", archive], cwd=extracted, check=True)
    tree = extracted / name
    env = dict(os.environ, CARGO_HOME=str(tmp / "cargo"), CARGO_NET_OFFLINE="true",
               CARGO_TARGET_DIR=str(tmp / "target"), SOURCE_DATE_EPOCH=epoch, TMPDIR=str(tmp))
    # Both Rust panic locations and Qt assertions (__FILE__) embed absolute paths.
    # Map temporary sources and user-local SDK paths for both native compilers.
    paths = [(Path.home(), "/usr/src/sdk"), (ROOT, "/usr/src/genjey"),
             (tmp, "/usr/src/genjey/build")]
    mappings = [f"{origin}={replacement}" for origin, replacement in paths]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(f"--remap-path-prefix={m}" for m in mappings)
    env["CC_SHELL_ESCAPED_FLAGS"] = "1"
    native_flags = shlex.join(f"-ffile-prefix-map={m}" for m in mappings)
    for variable in ("CFLAGS", "CXXFLAGS"):
        env[variable] = (env.get(variable, "") + " " + native_flags).strip()
    subprocess.run(["python3", "scripts/licenses.py", "--check"], cwd=tree, env=env, check=True)
    if not args.source_only:
        files.append(package_files(tree, env, tmp, version, args.verify))
    checksums.write_text("".join(f"{digest(path)}  {path.name}\n" for path in files))
    for path in [*files, checksums]:
        with path.open("rb") as src, (args.output / path.name).open("xb") as dst:
            shutil.copyfileobj(src, dst)
    subprocess.run(["sha256sum", "--check", checksums.name], cwd=args.output, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--public-bundle", action="store_true",
                       help="make a one-commit Git bundle for the first public release, without building")
    modes.add_argument("--source-only", action="store_true", help="skip the Ubuntu binary")
    modes.add_argument("--verify", action="store_true", help="run core and desktop-offscreen before packaging")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    require((ROOT / ".git").exists(), "Run from a Git checkout. In a source archive use cargo xtask package --target ubuntu.")
    revision = output("git", "rev-parse", "HEAD")
    subprocess.run(["git", "diff", "--quiet", revision, "--"], cwd=ROOT, check=True)
    print(f"Packaging commit {revision}. Untracked files are excluded.", flush=True)
    with tempfile.TemporaryDirectory(prefix="genjey-release-") as tmp:
        build(Path(tmp), revision, args)


if __name__ == "__main__":
    main()
