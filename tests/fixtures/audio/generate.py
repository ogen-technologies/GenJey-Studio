#!/usr/bin/env python3
"""Rebuild original synthetic MP3 test assets using installed FFmpeg/libmp3lame.
No downloaded samples. PCM source is transient; original signals are CC0-1.0.
Run from the repository root: python3 tests/fixtures/audio/generate.py
"""
from pathlib import Path
import math
import struct
import subprocess
import tempfile
import wave

root = Path(__file__).resolve().parent
for name, rate, channels, frames in [
    ("synthetic-mono-44100.mp3", 44100, 1, 4410),
    ("synthetic-stereo-48000.mp3", 48000, 2, 12000),
]:
    # These are our own simple tones, safely below clipping. Distinct L/R tones
    # allow the decoder test to detect unintended downmixing or duplicated stereo.
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        wav = Path(temporary) / "signal.wav"
        with wave.open(str(wav), "wb") as writer:
            writer.setnchannels(channels)
            writer.setsampwidth(2)
            writer.setframerate(rate)
            for index in range(frames):
                samples = [int(8192 * math.sin(2 * math.pi * hz * index / rate))
                           for hz in [440, 733][:channels]]
                writer.writeframesraw(struct.pack("<" + "h" * channels, *samples))
        subprocess.run([
            "/usr/bin/ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y",
            "-i", str(wav), "-map_metadata", "-1", "-c:a", "libmp3lame",
            "-b:a", "128k", "-write_xing", "1", str(root / name),
        ], check=True)
