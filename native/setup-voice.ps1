<#
  JARVIS — one file, one command, both voices.

      powershell -ExecutionPolicy Bypass -File native\setup-voice.ps1

  Everything lands in %USERPROFILE%\.jarvis, which the app already looks in:

      models\ggml-base.en.bin                 Whisper, hearing      ~142 MB
      models\<Voice>.onnx                     Piper, speaking        ~63 MB
      models\<Voice>.onnx.json                its config
      piper\piper_windows_amd64\piper.exe     the Piper engine       ~22 MB

  Flags:
      -Voice en_US-ljspeech-medium   pick another Piper voice (en_US-lessac-medium,
                                     en_GB-alba-medium, ...). Public-domain LJ
                                     Speech is the default.
      -LongModel                     ggml-small.en.bin instead of base (~466 MB)
      -SkipWhisper                   only set up speaking
      -SkipPiper                     only set up hearing
      -Test                          play one spoken line when done
#>

[CmdletBinding()]
param(
    [string]$Voice = "en_US-ljspeech-medium",
    [switch]$SkipWhisper,
    [switch]$SkipPiper,
    [switch]$LongModel,
    [switch]$Test
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # the progress bar makes downloads crawl

$Root = Join-Path $env:USERPROFILE ".jarvis"
$Models = Join-Path $Root "models"
$PiperRoot = Join-Path $Root "piper"
$PiperExe = Join-Path $PiperRoot "piper_windows_amd64\piper.exe"

New-Item -ItemType Directory -Force -Path $Models | Out-Null

function Get-Known {
    param([string]$Url, [string]$Path)

    if (Test-Path $Path) {
        $size = (Get-Item $Path).Length
        if ($size -gt 0) {
            Write-Host ("  have   {0} ({1:N1} MB)" -f (Split-Path $Path -Leaf), ($size / 1MB))
            return
        }
    }

    Write-Host ("  get    {0}" -f (Split-Path $Path -Leaf))
    $temp = "$Path.part"
    Invoke-WebRequest -Uri $Url -OutFile $temp -UseBasicParsing
    Move-Item -Force $temp $Path
    Write-Host ("         {0:N1} MB" -f ((Get-Item $Path).Length / 1MB))
}

Write-Host ""
Write-Host "JARVIS voice setup"
Write-Host "  into $Root"
Write-Host ""

if (-not $SkipWhisper) {
    $whisper = if ($LongModel) { "ggml-small.en.bin" } else { "ggml-base.en.bin" }
    Write-Host "Hearing (Whisper)"
    Get-Known `
        -Url "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/$whisper?download=true" `
        -Path (Join-Path $Models $whisper)
    Write-Host ""
}

if (-not $SkipPiper) {
    Write-Host "Speaking (Piper)"

    $zip = Join-Path $PiperRoot "piper_windows_amd64.zip"
    New-Item -ItemType Directory -Force -Path $PiperRoot | Out-Null

    if (Test-Path $PiperExe) {
        Write-Host "  have   piper_windows_amd64\piper.exe"
    }
    else {
        Get-Known `
            -Url "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip" `
            -Path $zip
        Write-Host "  unpack piper_windows_amd64"
        Expand-Archive -Path $zip -DestinationPath $PiperRoot -Force
        Remove-Item -Force $zip
    }

    # en_US-ljspeech-medium  ->  en / en_US / ljspeech / medium
    $parts = $Voice -split "-"
    if ($parts.Count -ne 3) {
        throw "Voice must look like en_US-ljspeech-medium, not '$Voice'."
    }
    $locale = $parts[0]
    $name = $parts[1]
    $quality = $parts[2]
    $lang = ($locale -split "_")[0]
    $base = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/$lang/$locale/$name/$quality/$Voice"

    $onnx = Join-Path $Models "$Voice.onnx"
    Get-Known -Url "$base.onnx?download=true" -Path $onnx
    Get-Known -Url "$base.onnx.json?download=true" -Path "$onnx.json"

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
