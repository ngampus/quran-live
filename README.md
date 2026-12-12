# Quran Live 24/7

Lightweight Rust desktop app that streams Quran recitation to YouTube Live
around the clock from a Windows RDP/VPS:

- Seamless-loop ambient footage
- Audio visualizer (FFmpeg `showspectrum`)
- **Word-by-word** Arabic with the active word highlighted in gold,
  Latin transliteration, Indonesian and English meanings, plus full
  ayah translations (Kemenag ID + Saheeh International EN)
- Supervisor with watchdog, auto-restart with backoff, and resume from
  the last recitation position after a crash
- Stream key stored in Windows Credential Manager, never in files/logs

## Architecture

Rust is the brain, FFmpeg is the muscle. A Tauri 2 shell (static HTML
frontend, no build step) drives a small Rust core that caches Quran data
locally (Quran.com API v4: words, transliteration, ID/EN word meanings,
per-word audio segments), generates ASS subtitles (libass handles Arabic
shaping/RTL), and supervises one long FFmpeg process:

```
footage loop + recitation audio + visualizer + ASS word-by-word
  -> x264 (720p/1080p30) + AAC -> RTMPS YouTube
```

## Layout

- `app/` — core library + CLI (`fetch`, `ass`, `cmd`, `supervise`)
- `src-tauri/` — desktop shell (tray, Credential Manager, start/stop)
- `ui/` — static frontend
- `prototype/` — Al-Fatihah proof of pipeline
- `benchmark-rdp.ps1` — encode benchmark for the target RDP
- `PLAN.md` — research notes, architecture, roadmap (Indonesian)
- `README-APP.md` — build & run instructions (Indonesian)

## Build

GitHub Actions builds the Windows exe on every push
(`.github/workflows/build-windows.yml`); download it from the workflow
run artifacts. FFmpeg must be on PATH on the streaming machine
(`winget install Gyan.FFmpeg`).

## Status

Core verified (unit tests + crash/restart simulation). Windows shell
build is verified by CI. Full 114-surah cycle data cache is next.

Please respect the rights of recitation recordings, translations, and
footage you stream; Quranic text itself is free, recordings are not
automatically so.
