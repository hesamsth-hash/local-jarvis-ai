<#
  JARVIS — one file, one command, both voices.

      powershell -ExecutionPolicy Bypass -File native\setup-voice.ps1

  Everything lands in %USERPROFILE%\.jarvis, which the app already looks in:

      models\ggml-base.en.bin                 Whisper, hearing      ~142 MB
      models\<Voice>.onnx                     Piper, speaking        ~63 MB
      models\<Voice>.onnx.json                its config
      piper\piper.exe                         the Piper engine       ~22 MB

  The engine comes from GitHub. The two model files come from HuggingFace, whose
  download CDN (us.aws.cdn.hf.co) is blocked on some networks — including the
  one this was first run on. The script reports that plainly instead of dying
  mid-way, and -Proxy lets it go through a local proxy when one is running:

      -Proxy 127.0.0.1:10808

  Flags:
      -Voice en_US-lessac-medium    pick another Piper voice (en_GB-alba-medium,
                                     en_US-ryan-high, ...). The male British
                                     voice en_GB-alan-medium is the default.
      -LongModel                     ggml-small.en.bin instead of base (~466 MB)
      -SkipWhisper                   only set up speaking
      -SkipPiper                     only set up hearing
      -Proxy host:port               send downloads through a proxy
      -Test                          play one spoken line when done
#>

[CmdletBinding()]
param(
    [string]$Voice = "en_GB-alan-medium",
    [switch]$SkipWhisper,
    [switch]$SkipPiper,
    [switch]$LongModel,
    [string]$Proxy = "",
    [switch]$Test
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # the progress bar makes downloads crawl

# Windows PowerShell 5.1 still negotiates TLS 1.0 by default; HuggingFace and
# GitHub both refuse it. curl.exe ships with Windows 10+ and gets this right on
# its own, so it is used when present.
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 }
catch { }

$Root = Join-Path $env:USERPROFILE ".jarvis"
$Models = Join-Path $Root "models"
$PiperRoot = Join-Path $Root "piper"
$PiperExe = Join-Path $PiperRoot "piper.exe"
$HaveCurl = [bool](Get-Command curl.exe -ErrorAction SilentlyContinue)

New-Item -ItemType Directory -Force -Path $Models | Out-Null

# Tries each URL in turn and leaves a complete file at $Path, or throws.
function Get-Known {
    param([string[]]$Urls, [string]$Path)

    $name = Split-Path $Path -Leaf

    if (Test-Path $Path) {
        $size = (Get-Item $Path).Length
        if ($size -gt 0) {
            Write-Host ("  have   {0} ({1:N1} MB)" -f $name, ($size / 1MB))
            return
        }
    }

    $temp = "$Path.part"
    Write-Host ("  get    {0}" -f $name)

    $done = $false
    foreach ($url in $Urls) {
        for ($attempt = 1; $attempt -le 4; $attempt++) {
            $ok = $false
            if ($HaveCurl) {
                # -C - resumes the .part file, so a stall costs only the stall
                # instead of the whole download; --speed-time aborts a dead
                # connection rather than hanging on it forever.
                $curlArgs = @(
                    "-L", "--fail", "--silent", "--show-error",
                    "--connect-timeout", "20",
                    "--speed-limit", "2048", "--speed-time", "30",
                    "-C", "-", "-o", $temp, $url
                )
                if ($Proxy) { $curlArgs = @("-x", $Proxy) + $curlArgs }
                & curl.exe @curlArgs
                $ok = ($LASTEXITCODE -eq 0)
            }
            else {
                $web = @{ Uri = $url; OutFile = $temp; UseBasicParsing = $true }
                if ($Proxy) { $web["Proxy"] = "http://$Proxy" }
                try { Invoke-WebRequest @web; $ok = $true } catch { }
            }

            if ($ok -and (Test-Path $temp) -and ((Get-Item $temp).Length -gt 0)) {
                $done = $true
                break
            }

            $have = 0
            if (Test-Path $temp) { $have = (Get-Item $temp).Length }
            Write-Host ("  retry  {0} (attempt {1} of 4, {2:N1} MB so far)" -f $name, $attempt, ($have / 1MB))
            Start-Sleep -Seconds 2
        }
        if ($done) { break }
    }

    if ($done) {
        Move-Item -Force $temp $Path
        Write-Host ("         {0:N1} MB" -f ((Get-Item $Path).Length / 1MB))
        return
    }

    throw @"
Couldn't download $name from any of:
  $($Urls -join "`n  ")

HuggingFace serves model files from us.aws.cdn.hf.co, which some networks
block. If you have a VPN or a local proxy, turn it on and re-run, or:

  -Proxy 127.0.0.1:10808

Nothing else in JARVIS needs this: without the models it still answers by
typing and speaks with the Windows voice.
"@
}

Write-Host ""
Write-Host "JARVIS voice setup"
Write-Host "  into $Root"
if ($Proxy) { Write-Host "  via proxy $Proxy" }
Write-Host ""

if (-not $SkipWhisper) {
    $whisper = if ($LongModel) { "ggml-small.en.bin" } else { "ggml-base.en.bin" }
    Write-Host "Hearing (Whisper)"
    # No query string: PowerShell would read `$whisper?download` as one variable
    # name and silently build a broken URL.
    Get-Known -Path (Join-Path $Models $whisper) -Urls @(
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/${whisper}",
        "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/${whisper}"
    )
    Write-Host ""
}

if (-not $SkipPiper) {
    Write-Host "Speaking (Piper)"

    $zip = Join-Path $PiperRoot "piper_windows_amd64.zip"
    New-Item -ItemType Directory -Force -Path $PiperRoot | Out-Null

    # The release zip's root is piper\, and a hand unzip can leave
    # piper_windows_amd64\ behind: flatten and locate before deciding to
    # download, so an older layout is repaired instead of fetched again.
    $inner = Join-Path $PiperRoot "piper"
    if (Test-Path (Join-Path $inner "piper.exe")) {
        Get-ChildItem -Force $inner | Move-Item -Destination $PiperRoot -Force
        Remove-Item -Recurse -Force $inner
    }
    if (-not (Test-Path $PiperExe)) {
        $found = Get-ChildItem -Path $PiperRoot -Recurse -Filter "piper.exe" -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($found) { $PiperExe = $found.FullName }
    }

    if (Test-Path $PiperExe) {
        Write-Host "  have   piper.exe"
    }
    else {
        Get-Known -Path $zip -Urls @(
            "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip"
        )
        Write-Host "  unpack piper"
        Expand-Archive -Path $zip -DestinationPath $PiperRoot -Force
        Remove-Item -Force $zip
        if (Test-Path (Join-Path $inner "piper.exe")) {
            Get-ChildItem -Force $inner | Move-Item -Destination $PiperRoot -Force
            Remove-Item -Recurse -Force $inner
        }
    }

    # en_US-lessac-medium  ->  en / en_US / lessac / medium
    $parts = $Voice -split "-"
    if ($parts.Count -ne 3) {
        throw "Voice must look like en_US-ljspeech-medium, not '$Voice'."
    }
    $locale = $parts[0]
    $name = $parts[1]
    $quality = $parts[2]
    $lang = ($locale -split "_")[0]
    $base = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/$lang/$locale/$name/$quality/$Voice"
    $mirror = "https://hf-mirror.com/rhasspy/piper-voices/resolve/v1.0.0/$lang/$locale/$name/$quality/$Voice"

    $onnx = Join-Path $Models "$Voice.onnx"
    Get-Known -Path $onnx -Urls @("${base}.onnx", "${mirror}.onnx")
    Get-Known -Path "$onnx.json" -Urls @("${base}.onnx.json", "${mirror}.onnx.json")

    Write-Host ""
}

$havePiper = Test-Path $PiperExe
$haveVoice = Test-Path (Join-Path $Models "$Voice.onnx")

if ($Test -and $havePiper -and $haveVoice) {
    $wav = Join-Path $env:TEMP "jarvis-setup-test.wav"
    Write-Host "Test"
    "Good evening, sir. All systems are online." |
        & $PiperExe -m (Join-Path $Models "$Voice.onnx") -f $wav
    (New-Object System.Media.SoundPlayer $wav).PlaySync()
    Remove-Item -Force $wav -ErrorAction SilentlyContinue
    Write-Host "  voice  played a line"
    Write-Host ""
}

Write-Host "Done. Start JARVIS with:"
Write-Host "  cd native; cargo run --release"
Write-Host ""
Write-Host "The VOICE panel shows what it found, e.g. 'piper · $Voice'."
Write-Host "Optional overrides:"
Write-Host "  JARVIS_WHISPER_MODEL, JARVIS_WHISPER_LANG=en|auto"
Write-Host "  JARVIS_PIPER, JARVIS_PIPER_VOICE, JARVIS_PIPER_LENGTH_SCALE"
Write-Host ""
