# FFmpeg 7.0.2 — Linux x86_64

- Provider: [John Van Sickle static builds](https://johnvansickle.com/ffmpeg/)
- Archive: `https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz`
- Expected archive SHA-256: `abda8d77ce8309141f83ab8edf0596834087c52467f6badf376a6a2a4c87cf67`
- Programs present in the provider archive and this package: `ffmpeg` and `ffprobe`; the archive contains no `ffplay` binary.
- License configuration verified with `ffmpeg -buildconf`: `--enable-gpl`, `--enable-version3`, `--enable-static`; no `--enable-nonfree`. The resulting FFmpeg build is GPLv3-or-later. `FFMPEG-LICENSE.txt` contains the GPLv3 text supplied with the archive.
- Encoders verified with `ffmpeg -encoders`: `libx264`, `libx265`, `libwebp`, `libopus`, and `libmp3lame` are present.
- Filters verified with `ffmpeg -filters`: `zscale`, `tonemap`, `loudnorm`, `tile`, and `concat` are present. `drawtext` is absent, even though FreeType support is enabled; applications must not rely on it.
- These are build capabilities, not a guarantee that every input/output container and codec combination is compatible.

The provider archive contains no C/C++ source files and only supplies `GPLv3.txt` as a license notice. The corresponding source for FFmpeg and its bundled dependencies is not included in this package. Before redistributing these binaries, verify and satisfy the source-code and notice obligations for the exact build; consult the [FFmpeg legal page](https://ffmpeg.org/legal.html) and the [FFmpeg 7.0.2 source release](https://ffmpeg.org/releases/ffmpeg-7.0.2.tar.xz). This file is factual build metadata, not legal advice.