# fastinit.ps1 — bootstrap-обёртка для Windows. Скачивает бинарь при первом запуске.
# Использование: .\fastinit.ps1 [args...]

$ErrorActionPreference = "Stop"

$FastinitHome = Join-Path $env:USERPROFILE ".fastinit"
$BinDir = Join-Path $FastinitHome "bin"
$BinPath = Join-Path $BinDir "fastinit.exe"

# TODO: заменить на реальный репозиторий после первого релиза
$Repo = "diecorporationsdie/FastInit-All-Env-In-One"
$Version = "latest"

function Get-Target {
    $arch = $env:PROCESSOR_ARCHITECTURE
    switch ($arch) {
        "AMD64" { return "windows-x86_64" }
        "ARM64" { return "windows-aarch64" }
        default { return "unsupported" }
    }
}

function Download-Bin {
    $target = Get-Target
    if ($target -eq "unsupported") {
        Write-Host "❌ Не поддерживаемая платформа: $env:PROCESSOR_ARCHITECTURE" -ForegroundColor Red
        exit 1
    }

    New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

    $url = "https://github.com/$Repo/releases/$Version/download/fastinit-$target.exe"
    Write-Host "→ Скачиваем fastinit ($target)..."
    Write-Host "   $url"

    try {
        Invoke-WebRequest -Uri $url -OutFile $BinPath -UseBasicParsing
    } catch {
        Write-Host "❌ Не удалось скачать бинарь. Проверьте интернет." -ForegroundColor Red
        exit 1
    }

    Write-Host "✅ Установлен в $BinPath" -ForegroundColor Green
}

if (-not (Test-Path $BinPath)) {
    Download-Bin
}

& $BinPath @args
