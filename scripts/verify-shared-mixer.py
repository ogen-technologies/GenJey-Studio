"""Exercise 127 inputs through one shared insert with the release executables."""
import json
import os
import subprocess
import sys
import wave
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory

BIN = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release"


def load(folder):
    return json.loads((folder / "project.json").read_bytes())


def save(folder, data):
    (folder / "project.json").write_text(json.dumps(data, ensure_ascii=False))


def render(*args):
    subprocess.run([BIN / "studio-render", *args], check=True, timeout=60)


def demo(folder, dense):
    render("demo", folder)
    if dense:
        doc = load(folder)
        d = doc["document"]
        assert len(d["tracks"]) == 3
        # The Qt scenario then isolates one clip and adds one summing bus.
        for n in range(4, 127):
            uid = d["next_id"]
            d["next_id"] += 1
            d["tracks"].append(dict(d["tracks"][n % 3], id=uid, name=f"Audio {n:03d}"))
            routes = d["routing"]["connections"]
            routes.append(dict(routes[0], id={"Main": uid}, source={"TrackOutput": uid}))
        save(folder, doc)
    env = dict(os.environ, QT_QPA_PLATFORM="offscreen", QT_QUICK_BACKEND="software",
               STUDIO_NO_AUDIO="1", STUDIO_TRACK_FX_UI="1",
               STUDIO_SCREENSHOT=str(folder / "window.png"))
    subprocess.run([BIN / "studio-desktop", folder, "--smoke"], check=True, env=env, timeout=90)
    d = load(folder)["document"]
    bus, = [t for t in d["tracks"] if t["kind"] == "Bus"]
    assert len(bus["effects"]) == 1
    inputs = {r["id"]["Main"] for r in d["routing"]["connections"]
              if r["destination"] == {"BusInput": bus["id"]}}
    assert inputs == {t["id"] for t in d["tracks"] if t["kind"] == "Audio"}
    assert len(inputs) == (127 if dense else 4)
    return (folder / "window.png.effects.wav").read_bytes()


def stress(temp):
    reference = demo(temp / "reference", False)
    dense = demo(temp / "dense", True)
    assert dense == reference
    print("SHARED_BUS_WAV_EQUAL", sha256(dense).hexdigest())
    # Make the third project independent of the Qt history and source directory.
    fresh = temp / "populated"
    render("demo", fresh)
    source = load(temp / "dense")
    d = source["document"]
    occupied = {s["track"] for s in d["placements"]}
    originals = d["clips"][:]
    for i, t in enumerate(t for t in d["tracks"] if t["kind"] == "Audio"):
        t["gain"] = 1 / 50
        if t["id"] not in occupied:
            uid = d["next_id"]
            d["next_id"] += 1
            d["clips"].append(dict(originals[i % 3], id=uid, name=t["name"]))
            d["placements"].append({"track": t["id"], "clip": uid, "start": 0})
    assert len({s["track"] for s in d["placements"] if s["start"] == 0}) == 127
    save(fresh, source)
    out = fresh / "sum.wav"
    render("export", fresh, out, "48000")
    with wave.open(str(out), "rb") as wav:
        assert wav.getparams()[:4] == (2, 2, 48000, 444000)
        assert any(wav.readframes(wav.getnframes()))
    print("SHARED_BUS_127_CLIPS", sha256(out.read_bytes()).hexdigest())


if __name__ == "__main__":
    if len(sys.argv) > 1:
        target = Path(sys.argv[1]).resolve()
        target.mkdir()
        stress(target)
    else:
        with TemporaryDirectory() as temp:
            stress(Path(temp))
