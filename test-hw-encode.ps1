# Uji hardware encoder BENAR-BENAR jalan atau cuma terdaftar di build ffmpeg.
# Daftar -encoders hanya menunjukkan ffmpeg-nya mendukung; hardware-nya
# belum tentu ada di RDP. Script ini mencoba encode sungguhan 10 detik
# 1080p30 dengan tiap encoder dan melaporkan hasilnya.
#
# Pakai: powershell -ExecutionPolicy Bypass -File test-hw-encode.ps1

$ErrorActionPreference = "Continue"

Write-Host "=== GPU yang terdeteksi Windows ===" -ForegroundColor Cyan
Get-CimInstance Win32_VideoController | ForEach-Object { Write-Host ("- " + $_.Name) }

function Test-Encoder($name, $extra) {
    Write-Host "`n=== $name : encode 1080p30 10 detik ===" -ForegroundColor Cyan
    $args = @("-hide_banner", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=10",
              "-c:v", $name) + $extra + @("-b:v", "8000k", "-f", "null", "-")
    $out = & ffmpeg @args 2>&1
    $speedLine = $out | Select-String "speed=" | Select-Object -Last 1
    if ($LASTEXITCODE -eq 0 -and $speedLine) {
        Write-Host "JALAN! $speedLine" -ForegroundColor Green
    } else {
        $err = $out | Select-String "error|Error|failed|Cannot|No capable|not supported|Initialize" | Select-Object -First 2
        Write-Host "TIDAK JALAN (exit $LASTEXITCODE)" -ForegroundColor Yellow
        $err | ForEach-Object { Write-Host ("  " + $_.Line.Trim()) }
    }
}

Test-Encoder "h264_nvenc" @("-preset", "p4")
Test-Encoder "h264_qsv"   @("-preset", "medium")
Test-Encoder "h264_amf"   @("-quality", "balanced")

Write-Host "`nKirim seluruh output ini ke Muse."
