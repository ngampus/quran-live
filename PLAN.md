# Quran Live 24/7 — Rust desktop app untuk RDP

Status: prototype pipeline terbukti (Al-Fatihah), inti Rust v0.1 dibangun
(`app/`: fetch data, generator ASS, builder perintah FFmpeg).
Spek RDP diterima 2026-12-12: **Intel Xeon Platinum 8370C @2,80 GHz,
4 virtual processors, RAM ±56 GB, bandwidth up to 1 Gbps** (VM).
Menunggu: hasil benchmark encode di RDP, qari, channel, footage.

## Temuan riset (2026-12-12)

### QuranCaption (referensi)
- Repo: https://github.com/zonetecde/QuranCaption — 313 stars, aktif,
  stack **Svelte + TypeScript + Rust + Tauri + Python**, sidecar
  `ffmpeg`/`ffprobe`/`yt-dlp` di `src-tauri/binaries/`.
- Itu **editor video** (import audio → AI subtitle → export file), BUKAN
  live streamer. Yang kita ambil: pola arsitekturnya (Tauri + ffmpeg
  sidecar), bukan fork-nya. Lisensi repo "Other" (NOASSERTION) — jangan
  copy code-nya tanpa cek LICENCE; bangun bersih dari nol lebih aman.
- Fitur WBW-nya: highlight kata, glow, terjemahan per kata — semua bisa
  ditiru di ASS/libass.

### Data Qur'an (terverifikasi live ke API, bukan asumsi)
Quran.com API v4 menyediakan persis yang dibutuhkan, dalam satu sumber:
- Kata Arab Uthmani + transliterasi Latin + arti per kata **Bahasa
  Indonesia** dan **English** (cek 1:1: بِسْمِ / bis'mi / "dengan nama" /
  "In (the) name").
- Terjemahan ayat: ID Kemenag (id 33), EN Saheeh International (id 20).
- Audio per surah + **segment timestamp per kata** `[word, start_ms, end_ms]`
  (cek Mishary Alafasy id 7, Al-Fatihah: 46,5 dtk, segment lengkap).
  Catatan: API kadang mengeluarkan marker aneh seperti `[1]` — harus
  difilter (sudah ditangani di prototype).
- Caveat: API Foundation baru butuh registrasi client; legacy v4 masih
  jalan tanpa auth. Untuk produksi: unduh sekali, cache lokal di RDP
  (SQLite/JSON), app tidak tergantung API saat live. Cek syarat pakai +
  atribusi terjemahan sebelum publikasi.

## Arsitektur yang diusulkan

Prinsip: **Rust = otak (orchestrator), FFmpeg = otot (media engine).**
Rust tidak render frame sendiri — itu yang bikin ringan dan stabil 24/7,
persis pola QuranCaption.

```
┌─ Tauri 2 (Rust + Svelte) ────────────────────────────────┐
│ UI: pilih qari/surah/footage/tema, Start/Stop, health    │
│ Supervisor: spawn/monitor ffmpeg, auto-restart + backoff │
│ State: posisi terakhir (surah + detik) → resume crash    │
│ Data: cache lokal kata/terjemahan/segment (SQLite)       │
│ Secret: stream key di Windows Credential Manager (DPAPI) │
└──────────────┬───────────────────────────────────────────┘
               │ spawn 1 proses ffmpeg per siklus khatam
               ▼
  footage loop (-stream_loop -1, pre-made seamless)
    + audio concat 114 surah (concat demuxer)
    + visualizer (showspectrum/showwaves dari audio yang sama)
    + panel + ASS word-by-word (libass: shaping Arab + bidi)
    → x264 veryfast, CBR, keyframe 2 dtk, AAC 128k
    → RTMPS YouTube (persistent stream key)
```

Kenapa satu ffmpeg panjang, bukan per surah: transisi antar surah tanpa
gap/disconnect. ASS digenerate Rust untuk seluruh siklus dengan offset
kumulatif. Kalau crash di tengah: Rust generate ulang ASS mulai dari
posisi resume + `-ss` di audio, lalu reconnect — YouTube menahan live
beberapa saat saat encoder putus, dan stream key persisten membuat URL
live tidak berubah.

### Tampilan (sudah terbukti di prototype)
- Atas: nama surah · ayat · qari.
- Panel tengah-bawah: Arab besar, kata aktif **emas** mengikuti bacaan;
  di bawahnya transliterasi Latin dengan kata aktif emas yang sama;
  baris arti kata aktif `ID · EN`; lalu terjemahan ayat ID dan EN.
- Ayat panjang: kata di-chunk per halaman (≤9 kata) supaya tidak overflow
  (Al-Baqarah 282 aman).
- Visualizer spectrum tipis di dasar panel, alpha rendah.
- Footage: ambient seamless loop, digelapkan + vignette; bisa rotasi
  per juz/surah. Seamless dibuat sekali di awal (crossfade head-tail),
  bukan berharap footage mentah kebetulan nyambung.

### Ketahanan 24/7 di RDP
- Watchdog: baca progress ffmpeg (frame/bitrate/speed); speed <0.95x
  berkepanjangan atau proses mati → restart dari state terakhir.
- Auto-start: Task Scheduler saat logon / Windows service; tray icon.
- Log rotasi harian; health lokal (uptime, posisi, restart count).
- Encoding tanpa GPU di RDP Cheripik (4 vCPU Xeon 8370C, RAM ±56 GB,
  1 Gbps): RAM dan bandwidth jauh di atas kebutuhan (app <500 MB;
  8 Mbps ≈ 2,6 TB/bulan). Yang menentukan hanya CPU. Tiga profil diuji
  dengan `benchmark-rdp.ps1` (beban sama seperti live asli), syarat
  lolos speed ≥1,3x realtime: A) 720p30 veryfast 4,5 Mbps,
  B) 1080p30 superfast 8 Mbps (target), C) 1080p30 veryfast 8 Mbps.
  Catatan: screenshot Task Manager menunjukkan CPU 100% — cek proses
  apa yang memakan CPU di RDP itu; live butuh headroom, jangan berbagi
  dengan beban berat lain.

### Risiko yang harus sadar dari awal
1. **Hak rekaman qari + footage**: teks Qur'an bebas, rekaman audio dan
   footage tidak otomatis bebas. Content ID bisa claim/mute/interrupt
   live. Pilih sumber yang lisensinya jelas untuk rebroadcast.
2. **Monetisasi**: loop 24/7 rawan dinilai reused/repetitive content.
   Nilai orisinal kita: WBW edukatif ID+EN+transliterasi, jadwal tema,
   tampilan khas. Tetap bukan jaminan lolos YPP.
3. **Arsip live >12 jam** tidak dijamin tersimpan — jangan andalkan
   arsip YouTube sebagai backup.

## Roadmap MVP
1. ✅ Prototype: data → ASS WBW → render Al-Fatihah + visualizer.
2. Generator data offline: unduh 114 surah (kata ID/EN/translit,
   terjemahan, segment 1 qari) → SQLite; unduh audio per surah.
3. ✅ CLI Rust `quran-live` v0.2 (fetch/ass/cmd/supervise). Sisa: ASS
   siklus penuh 114 surah (sekarang per surah + offset resume).
4. ✅ Supervisor + resume state + watchdog + log — teruji simulasi
   crash: restart backoff 2/5 dtk, posisi lanjut 20→40→60 dtk,
   stream key tidak bocor ke log.
5. ✅ UI Tauri ditulis (konfigurasi, preview, Start/Stop, health,
   tray, Credential Manager) + workflow GitHub Actions Windows.
   Belum ter-compile: VM Linux tidak punya WebKitGTK; build Windows
   pertama = verifikasi. Frontend statis tanpa build step (bukan
   Svelte) supaya lebih ringan.
6. Uji di RDP: private live 1 jam → 24 jam → publik.
7. Polish: rotasi footage, tema, jadwal (mis. Al-Kahf Jumat), overlay
   jam/jadwal sholat (opsional), multi-qari.

## Yang perlu diputuskan Cheripik
- Spek RDP: CPU/RAM, Windows versi, lokasi, kuota bandwidth.
- Qari pertama (usulan: Mishary Alafasy — segment terverifikasi).
- Channel: baru atau existing; target monetisasi atau dakwah saja.
- Footage: punya sendiri / stok berlisensi / generate ambient.
- Bahasa tampilan final: Arab + translit + ID + EN semua tampil
  (seperti prototype) atau toggle per bahasa.
