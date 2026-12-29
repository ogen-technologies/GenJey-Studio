# Original codec fixtures

These two MP3 files contain only mathematical tones created for Studio and are
released under CC0-1.0. No user recording, purchased sample or third-party music
is included. `generate.py` creates transient PCM WAV files and encodes them with
FFmpeg 8.0.1 / libmp3lame 3.100 (128 kbit/s, Xing gapless header).

| File | Channels | Rate | Source / gapless decoded frames |
| --- | --- | --- | --- |
| synthetic-mono-44100.mp3 | 1 | 44100 Hz | 4410 |
| synthetic-stereo-48000.mp3 | 2 | 48000 Hz | 12000 |

Expected dimensions test encoder-delay/padding removal and preservation of source
rate/channel layout. Lossy MP3 decoding is compared with tolerant signal metrics,
not exact equality with the source PCM. SHA-256 identifies the committed bytes;
regeneration with another FFmpeg/encoder version can produce different bytes.

```
1fa373dc9b0335375d234a7be15579a493f3fd1f12202d66b6210588462e8256  tests/fixtures/audio/synthetic-mono-44100.mp3
714a5a85cd0a142b0d7b3e2f3e29aa661f48982327a63013d9e697f4cc81a232  tests/fixtures/audio/synthetic-stereo-48000.mp3
```
