#!/bin/bash
# Run the delivered package inside this checkout, without Cargo or system install.
set -euo pipefail
studio_root=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$studio_root"
studio_version=$(awk '$0 == "[workspace.package]" {section=1; next} section && /^\[/ {exit} section && /^version = / {gsub(/"/, "", $3); print $3; exit}' Cargo.toml)
if [[ ! "$studio_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Version locale GenJey Studio invalide." >&2
    exit 1
fi
studio_package="$studio_root/dist/genjey-studio_${studio_version}_amd64.deb"
if [[ ! -f "$studio_package" || -L "$studio_package" ]]; then
    echo "Paquet local absent : $studio_package ; voir README.md pour le build." >&2
    exit 1
fi
studio_digest=$(sha256sum "$studio_package")
studio_digest=${studio_digest%% *}
studio_runtime="$studio_root/.tools/studio-runtime-$studio_version"
studio_stamp="$studio_runtime/package.sha256"
if [[ -e "$studio_runtime" || -L "$studio_runtime" ]]; then
    if [[ -L "$studio_runtime" || ! -f "$studio_stamp" || -L "$studio_stamp" || "$(cat "$studio_stamp")" != "$studio_digest" ]]; then
        echo "Cache de lancement différent du paquet courant : $studio_runtime. Aucun fichier remplacé." >&2
        exit 1
    fi
else
    mkdir -p "$studio_root/.tools"
    studio_staging=$(mktemp -d "$studio_root/.tools/.studio-runtime-$studio_version.XXXXXX")
    trap 'rm -rf -- "$studio_staging"' EXIT
    dpkg-deb --extract "$studio_package" "$studio_staging"
    printf '%s\n' "$studio_digest" > "$studio_staging/package.sha256"
    mv -T -- "$studio_staging" "$studio_runtime"
    trap - EXIT
fi
# Reuse the already available local SDK; this file never installs dependencies.
. scripts/env.sh
studio_binary="$studio_runtime/usr/bin/studio-desktop"
studio_libraries=$(ldd "$studio_binary")
if [[ "$studio_libraries" == *"not found"* ]]; then
    printf '%s\n' "$studio_libraries" >&2
    echo "Dépendances du paquet manquantes ; aucune modification système effectuée." >&2
    exit 1
fi
if [[ "${1:-}" == "--check" ]]; then
    printf 'GenJey Studio %s · paquet local %s\nBinaire : %s\nDépendances résolues. Session graphique et audio à vérifier au lancement.\n' "$studio_version" "$studio_digest" "$studio_binary"
    exit 0
fi
# Keep Qt caches local. Prefer a roomy memory-backed /tmp for the anonymous
# transformation files. Keep the private checkout fallback on other hosts.
export XDG_CACHE_HOME="$studio_root/.tools/session-cache"
mkdir -p "$XDG_CACHE_HOME"
if [[ $(stat -f -c %T /tmp) == tmpfs && -w /tmp ]] &&
    (( $(stat -f -c '%a * %S' /tmp) >= 1024 * 1024 * 1024 )); then
    export TMPDIR=/tmp
else
    export TMPDIR="$studio_root/.tools/session-tmp"
    mkdir -p "$TMPDIR"
    chmod 700 "$TMPDIR"
fi
export QML_DISABLE_DISK_CACHE=1
export QSG_RHI_SHADER_DISK_CACHE=0
if [[ "$#" == 0 ]]; then
    set -- "$studio_root/projects/mon-premier-son"
fi
exec "$studio_binary" "$@"
