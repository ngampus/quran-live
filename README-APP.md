# Quran Live — cara build & jalan di RDP Windows

## Struktur
- `app/` — core Rust (library + CLI): fetch data, generator ASS word-by-word,
  supervisor FFmpeg (watchdog, resume posisi, backoff restart).
- `src-tauri/` — shell desktop Tauri 2 (tray icon, Credential Manager).
- `ui/` — frontend statis (HTML/CSS/JS, tanpa build step).
- `prototype/` — bukti pipeline Al-Fatihah. `benchmark-rdp.ps1` — uji encode.

## Build (pilih satu)
1. **GitHub Actions (disarankan)**: push folder ini ke repo GitHub, jalankan
   workflow *Build Quran Live (Windows)*, unduh artifact
   `quran-live-windows` berisi `quran-live-app.exe`. Tidak perlu install
   toolchain di RDP.
2. **Di RDP langsung**: install Rust (rustup) + Visual Studio Build Tools
   (workload C++), lalu `cargo build --release` di `src-tauri/`.

Catatan jujur: shell Tauri belum bisa di-compile di VM Linux Muse
(tidak ada WebKitGTK), jadi build Windows pertama adalah verifikasi
compile-nya. Core Rust-nya sudah teruji penuh di Linux (unit test +
simulasi crash/restart supervisor).

## Prasyarat di RDP
- FFmpeg di PATH: `winget install Gyan.FFmpeg`
- Font Arab yang bagus, mis. Amiri Quran / Scheherazade New / Noto Naskh
  Arabic (nama font di style ASS: `Noto Naskh Arabic`).
- WebView2 runtime (sudah bawaan Windows 10/11 modern).

## Jalan
1. Siapkan data: `quran-live fetch --chapter 1 --reciter 7 --out data`
   (CLI dari `app/`), atau pakai data yang sudah di-cache.
2. Buka aplikasi, pilih footage loop + audio + file data JSON.
3. Pilih profil encode sesuai hasil `benchmark-rdp.ps1`.
4. Tempel URL RTMP + stream key YouTube sekali — tersimpan di Windows
   Credential Manager, tidak masuk file config/log.
5. **Mulai Live**. Tutup jendela = masuk tray, stream tetap jalan.
   Stop dari tombol Stop; Quit dari menu tray.

## Perilaku supervisor
- FFmpeg crash / progress macet >30 dtk / speed <0,85x selama 60 dtk
  → restart otomatis dengan backoff 2–60 dtk.
- Restart melanjutkan dari posisi bacaan terakhir (seek audio + ASS
  digeser), bukan mengulang surah dari awal.
- State di `state.json`, log di `supervisor.log` (folder data aplikasi).
- CLI tanpa UI juga bisa: `quran-live supervise --footage ... --audio ...
  --data data/chapter-1.json --mode rtmp` dengan env `QURAN_LIVE_RTMP`.
