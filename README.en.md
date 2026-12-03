# 🎬 CLI Video Clips

An autonomous Rust CLI for fast and precise cuts and multicut processing with portable `ffmpeg` and `ffprobe`.

## 🚀 Quick start

```bash
./start.sh --mode local doctor
```

`start.sh` supports `local`, `docker`, and `auto`; with no arguments in a terminal it presents a mode selector. The first build may download FFmpeg and Rust dependencies. FFmpeg is checked against its SHA-256 before extraction. Run the packaged CLI with `./dist/cli-video-clips doctor`.

## 🔒 Isolation

Cargo caches, downloads, FFmpeg, and build artifacts stay under `.local/`; `dist/` contains the static executable, FFmpeg, ffprobe, licenses, docs, and `SHA256SUMS`. Local builds require Linux x86_64 and Rust 1.93.1 with the musl target; tools are never installed without consent. Docker uses a Rust image pinned by version and digest and runs without network access.

## 📚 Repository contents

The repository keeps source, tests, documentation, build configuration, and `Cargo.lock`. Cargo downloads dependencies when building; downloaded libraries and generated binaries are not committed. `.local/`, `target/`, `dist/`, and media in `input/` and `output/` are excluded by `.gitignore`.

## 🧰 Available commands

- `doctor`: checks the packaged media binaries; exits with `3` when a tool is missing or broken.
- `cut <video>`: cuts using `--start` and `--end` or `--duration`; `fast` copies streams and warns about keyframes, while `precise` re-encodes with `libx264`.
- `multicut <video>`: accepts repeated `--range START..END`; `--join` concatenates completed segments.
- `join <video> <video>...`: compares streams and selects direct copy or normalization.
- No subcommand: opens the interactive menu when stdin is a TTY; exits with `2` without a TTY.
- `--help` and `--version`: CLI help and version.

## ✂️ Examples

```bash
./dist/cli-video-clips cut "sample clip.mp4" --start 00:00:10 --end 00:00:20 --mode precise
./dist/cli-video-clips cut "sample clip.mp4" --start 10 --duration 5 --mode fast
./dist/cli-video-clips multicut "sample clip.mp4" --range 00:00:10..00:00:15 --range 00:00:30..00:00:40 --mode precise --join --output highlights.mp4
./dist/cli-video-clips join "part one.mp4" "part two.mp4" --mode auto --yes --output joined.mp4
./dist/cli-video-clips join "part one.mp4" "part two.mp4" --mode normalize --width 1920 --height 1080 --fps 24 --yes
```

Videos must be in the top level of `input/` (or passed as `input/<file>`). `fast` copies streams and may start at an earlier keyframe; `precise` uses CRF `18`–`23` (default `20`) and x264 presets, defaulting to MP4. `--output` accepts a filename, never a path. Outputs are first written to temporary files in `output/`, verified, and published without overwriting; collisions get a suffix.

`join --mode auto` uses stream copy only when codecs, profiles, dimensions, pixel format, frame rate, time base, and audio streams match; differences are shown before confirmation. Otherwise it normalizes resolution, frame rate, video, and audio, adding silence to inputs without audio. Set `--width`, `--height`, and `--fps` to choose output targets; defaults come from the first video. Use `--yes` to confirm without a TTY; `--mode copy` exits with `2` when inputs are incompatible. The default name is `union_<timestamp>.<ext>` and output files are never overwritten.

Normalization keeps only the first video and audio stream; additional streams, subtitles, and attachments are omitted, with a warning shown before confirmation.

## 📦 Direct dependencies

| Crate | Purpose | Documentation |
|---|---|---|
| `anyhow` | Error context | [crates.io](https://crates.io/crates/anyhow) · [docs.rs](https://docs.rs/anyhow) |
| `clap` | Typed CLI and help | [crates.io](https://crates.io/crates/clap) · [docs.rs](https://docs.rs/clap) |
| `dialoguer` | Interactive menu | [crates.io](https://crates.io/crates/dialoguer) · [docs.rs](https://docs.rs/dialoguer) |
| `indicatif` | TTY/no-TTY spinner | [crates.io](https://crates.io/crates/indicatif) · [docs.rs](https://docs.rs/indicatif) |
| `serde_json` | `ffprobe` metadata | [crates.io](https://crates.io/crates/serde_json) · [docs.rs](https://docs.rs/serde_json) |
| `ctrlc` | FFmpeg process cancellation | [crates.io](https://crates.io/crates/ctrlc) · [docs.rs](https://docs.rs/ctrlc) |
| `tempfile` | Output and concat-list temporary files | [crates.io](https://crates.io/crates/tempfile) · [docs.rs](https://docs.rs/tempfile) |

`config/FFMPEG-BUILD-INFO.md` documents the actual build: GPLv3-or-later, `libx264`/`libx265`, WebP, Opus, and the available filters. `drawtext` and `ffplay` are not included. The provider archive contains the GPLv3 text but not the corresponding source; before redistributing `dist/`, verify and meet the source and notice obligations described in the [FFmpeg legal guide](https://ffmpeg.org/legal.html).

## 🧹 Cleanup

`./clean.sh` removes only the contents of `output/`. Use `--build`, `--cache`, `--docker`, or `--all` for additional artifacts; `--dry-run` previews and `--yes` confirms non-interactively. `input/` is never removed. Integration tests generate temporary media under `.local/test-runs/`; media cases report a skip when packaged FFmpeg tools are absent. Tests cover fast/precise cuts, collisions, partial failures, cancellation, compatible joins, and normalization of incompatible streams. Invalid usage/ranges exit with `2`, missing FFmpeg/ffprobe with `3`, and Ctrl+C during processing with `130`.

See `README.md` for Spanish.