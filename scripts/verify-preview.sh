#!/bin/bash
# Exercise the real preview player and both PCM channels on a private
# PipeWire graph. No devices, session manager, microphone or user server.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
. scripts/env.sh
binary="${1:-$CARGO_TARGET_DIR/release/studio-desktop}"
test -x "$binary"
private=$(mktemp -d "${TMPDIR:-/tmp}/studio-preview.XXXXXXXX")
server=
receiver=
studio=
cleanup_preview() {
    for id in "$studio" "$receiver" "$server"; do
        if [[ -n $id ]]; then
            kill "$id" 2>/dev/null || true
            wait "$id" 2>/dev/null || true
        fi
    done
    rm -rf -- "$private"
}
trap cleanup_preview EXIT
export XDG_RUNTIME_DIR="$private" PIPEWIRE_RUNTIME_DIR="$private" PIPEWIRE_REMOTE=studio-local
export PIPEWIRE_PROPS='{ adapter.auto-port-config = { mode = dsp position = preserve } }'
export TMPDIR="$private" XDG_CACHE_HOME="$private/cache" XDG_CONFIG_HOME="$private/config"
cat > "$private/virtual.conf" <<'CONFIG'
context.properties = {
  core.daemon = true
  core.name = studio-local
  support.dbus = false
  default.clock.rate = 48000
}
context.spa-libs = {
  audio.convert.* = audioconvert/libspa-audioconvert
  audio.adapt = audioconvert/libspa-audioconvert
  support.* = support/libspa-support
}
context.modules = [
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-metadata }
  { name = libpipewire-module-spa-node-factory }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-access }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-link-factory }
  { name = libpipewire-module-session-manager }
]
context.objects = [
 { factory = spa-node-factory args = {
      factory.name = support.node.driver
      node.name = Local-Driver
      node.group = pipewire.dummy
      priority.driver = 200000
 } }
]
CONFIG
timeout 90s pipewire -c "$private/virtual.conf" &
server=$!
for ((i=0;i<100;i++)); do
    if [[ -S "$private/studio-local" ]]; then break; fi
    sleep .02
done
[[ -S "$private/studio-local" ]] || { echo "Private PipeWire server unavailable" >&2; exit 1; }
timeout 65s pw-record --target=0 --raw --rate=48000 --channels=2 --format=f32 - >"$private/signal.pcm" &
receiver=$!
export QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software QML_DISABLE_DISK_CACHE=1
export STUDIO_NO_AUDIO=1 STUDIO_TEST_PRIVATE_PREVIEW=1
if [[ "${2:-}" == "--mastering" || "${2:-}" == "--mastering-end" ]]; then
    if [[ "$2" == "--mastering-end" ]]; then export STUDIO_MASTERING_END=1; fi
    "$(dirname "$binary")/studio-render" reference-demo "$private/project" >/dev/null
    export STUDIO_MASTERING_UI=1
else
    export STUDIO_ARRANGEMENT_UI=1
fi
export STUDIO_SCREENSHOT="$private/project/window.png"
timeout 70s "$binary" "$private/project" --smoke &
studio=$!
for ((i=0;i<440;i++)); do
    if timeout 1s pw-link -o | grep -q '^pw-play:output_FL$'; then break; fi
    sleep .05
done
for channel in FL FR; do
    timeout 2s pw-link "pw-play:output_$channel" "pw-record:input_$channel"
done
wait "$studio"
studio=
kill "$receiver" 2>/dev/null || true
wait "$receiver" || true
receiver=
python3 - "$private/signal.pcm" <<'PY'
import array, math, sys
samples = array.array('f')
with open(sys.argv[1], 'rb') as f:
    samples.frombytes(f.read())
assert len(samples) >= 48000*2 and len(samples) % 2 == 0
assert all(map(math.isfinite, samples))
peaks = [max(map(abs, samples[i::2])) for i in [0, 1]]
assert min(peaks) > 0.02, peaks
print('PRIVATE_PIPEWIRE_PCM_PASS',len(samples)//2,'stereo frames, peaks',peaks)
PY
