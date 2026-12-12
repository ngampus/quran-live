# Benchmark encode Quran Live 24/7 v2 - jalankan di RDP (PowerShell).
# v2 memakai footage loop ASLI (decode + scale) bukan gradient sintetis,
# karena generate gradient 1080p jauh lebih berat daripada decode file
# dan membuat hasil v1 terlalu pesimis, terutama di 1080p.
# Beban lain sama seperti live: panel + visualizer setengah resolusi + ASS.
# Syarat lolos: speed >= 1.3x realtime.
#
# Pakai (dari folder test kit):
#   powershell -ExecutionPolicy Bypass -File benchmark-rdp.ps1
# Footage dicari otomatis di .\footage\kaaba-tawaf-ihram-putih-loop-10s.mp4
# atau tentukan sendiri:  -Footage "C:\path\footage.mp4"

param(
    [string]$Footage = ".\footage\kaaba-tawaf-ihram-putih-loop-10s.mp4",
    [int]$Seconds = 45
)

$ErrorActionPreference = "Continue"

if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    Write-Host "ffmpeg tidak ditemukan di PATH. Install dulu: winget install Gyan.FFmpeg" -ForegroundColor Red
    exit 1
}
$useFootage = Test-Path $Footage
if ($useFootage) { Write-Host "Footage asli: $Footage" -ForegroundColor Green }
else { Write-Host "Footage tidak ditemukan, fallback gradient sintetis (hasil pesimis)." -ForegroundColor Yellow }

$ass = @"
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Arabic,Arial,84,&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,5,60,60,0,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:01:00.00,Arabic,,0,0,0,,{\an5\pos(960,600)}بِسْمِ ٱللَّهِ ٱلرَّحْمَٰنِ ٱلرَّحِيمِ
"@
$assPath = Join-Path $env:TEMP "quran-live-bench.ass"
Set-Content -Path $assPath -Value $ass -Encoding UTF8
$assEsc = $assPath -replace '\\', '/' -replace ':', '\:'

function Test-Profile($name, $w, $h, $preset, $kbps) {
    $s = $h / 720.0
    $panelX = [int](70 * $s); $panelW = $w - 2 * $panelX
    $panelY = [int](325 * $s); $panelH = [int](335 * $s)
    $specH = [int](52 * $s); $specY = [int](652 * $s)
    $fc = "[0:v]scale=${w}:${h},vignette=PI/4,drawbox=x=${panelX}:y=${panelY}:w=${panelW}:h=${panelH}:color=black@0.45:t=fill[bg];" +
          "[1:a]asplit=2[aout][avis];" +
          "[avis]showspectrum=s=$([int]($panelW/2))x$([int]($specH/2)):mode=combined:color=intensity:scale=cbrt:saturation=0.7,scale=${panelW}:${specH}:flags=bilinear,format=rgba,colorkey=0x000000:0.25:0.15[spec];" +
          "[bg][spec]overlay=${panelX}:${specY},ass='${assEsc}'[vout]"
    Write-Host "`n=== $name : ${w}x${h}30 preset=$preset ${kbps}kbps ($Seconds detik) ===" -ForegroundColor Cyan
    if ($useFootage) {
        $inArgs = @("-stream_loop", "-1", "-i", $Footage)
    } else {
        $inArgs = @("-f", "lavfi", "-i", "gradients=s=${w}x${h}:c0=0x06231f:c1=0x0b3d33:c2=0x14532d:c3=0x022c22:speed=0.015:r=30")
    }
    $out = & ffmpeg -hide_banner @inArgs `
        -f lavfi -i "sine=frequency=220:sample_rate=44100" -t $Seconds `
        -filter_complex $fc -map "[vout]" -map "[aout]" `
        -c:v libx264 -preset $preset -pix_fmt yuv420p -r 30 -g 60 -keyint_min 60 -sc_threshold 0 `
        -b:v "${kbps}k" -maxrate "${kbps}k" -bufsize "$($kbps*2)k" `
        -c:a aac -b:a 128k -f null - 2>&1
    $line = $out | Select-String "speed=" | Select-Object -Last 1
    Write-Host $line
    if ($line -match "speed=\s*([0-9.]+)x") {
        $speed = [double]$Matches[1]
        if ($speed -ge 1.3) { Write-Host "LOLOS (speed ${speed}x >= 1.3x)" -ForegroundColor Green }
        else { Write-Host "TIDAK LOLOS (speed ${speed}x < 1.3x)" -ForegroundColor Yellow }
    }
}

Write-Host "CPU: $((Get-CimInstance Win32_Processor).Name) / logical processors: $env:NUMBER_OF_PROCESSORS"
Test-Profile "A hemat"       1280 720  "veryfast"  4500
Test-Profile "B target"      1920 1080 "superfast" 8000
Test-Profile "D 1080 ringan" 1920 1080 "ultrafast" 10000
Test-Profile "E 720 ringan"  1280 720  "superfast" 4500
Write-Host "`nKirim hasil baris speed= ke Muse."
