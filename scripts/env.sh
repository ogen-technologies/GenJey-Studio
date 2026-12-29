# Run from the Studio root: . scripts/env.sh
STUDIO_ROOT="$PWD"
if ! test -f "$STUDIO_ROOT/Cargo.toml"; then return 1; fi
# Source this file from the integration checkout before entering a worktree.
# One default Cargo cache avoids duplicating dependencies for each agent/task.
if test -z "${CARGO_TARGET_DIR:-}"; then export CARGO_TARGET_DIR="$STUDIO_ROOT/target"; fi
if test -d "$STUDIO_ROOT/.tools/rust/bin"; then export PATH="$STUDIO_ROOT/.tools/rust/bin:$STUDIO_ROOT/.tools/rust/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld:$PATH"; fi
if test -d "$STUDIO_ROOT/.tools/cargo"; then export CARGO_HOME="$STUDIO_ROOT/.tools/cargo"; fi
if test -f "$STUDIO_ROOT/.tools/alsa/usr/include/alsa/asoundlib.h"; then export STUDIO_ALSA_INCLUDE="$STUDIO_ROOT/.tools/alsa/usr/include"; fi
if test -x "$STUDIO_ROOT/.tools/qt/usr/lib/qt6/bin/qmake6"; then
    export QMAKE="$STUDIO_ROOT/.tools/qt/usr/lib/qt6/bin/qmake6"
    export LD_LIBRARY_PATH="$STUDIO_ROOT/.tools/qt/usr/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export STUDIO_JACK_LIBRARY="$STUDIO_ROOT/.tools/qt/usr/lib/x86_64-linux-gnu/pipewire-0.3/jack/libjack.so.0"
fi
