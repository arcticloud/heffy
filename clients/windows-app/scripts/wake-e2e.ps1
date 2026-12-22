# Wake word end to end, with no microphone and no speakers: Windows (SAPI)
# says "Heffy, scroll down." into a WAV, `heffy --headless-test --fake` feeds
# it through the microphone path to a brain it starts itself, and the run
# passes when the brain heard the name and the request became a task.
#
# Offline only: fake planner, local decider, local speech to text (Parakeet),
# fake capture and input. Settings go to a throwaway %APPDATA%; no API key
# reaches the brain.
#
#   pwsh clients\windows-app\scripts\wake-e2e.ps1 -Heffy C:\ft-w\debug\heffy.exe -Python C:\ft-w\venv\Scripts\python.exe
#
# Needs the wake word and Parakeet models (heffy wake-model install;
# heffy speech-model install parakeet:v3) and a Python with the brain
# installed with the local-stt extra.
param(
    [Parameter(Mandatory = $true)][string]$Heffy,
    [Parameter(Mandatory = $true)][string]$Python,
    [int]$Port = 8811,
    [string]$Voice = "Microsoft Zira Desktop",
    [string]$Text = "Heffy, scroll down."
)
$ErrorActionPreference = "Stop"
$work = Join-Path ([IO.Path]::GetTempPath()) ("heffy-wake-e2e-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force $work | Out-Null
$wav = Join-Path $work "request.wav"

Add-Type -AssemblyName System.Speech
$tts = New-Object System.Speech.Synthesis.SpeechSynthesizer
$tts.SelectVoice($Voice)
$tts.SetOutputToWaveFile($wav)
$tts.Speak($Text)
$tts.Dispose()

$script = @(
    @{ settings = @{ brain_url = "ws://127.0.0.1:$Port/v1/session"; provider = "fake"; decider = "local";
            voice_local = $true; speech_model = "parakeet:v3"; wake_on = $true; wake_word = "Heffy";
            onboarded = $true; mode = "dry-run" } },
    @{ action = @{ type = "accept_disclosure" } },
    # Settings saved after startup (onboarded = true) do not arm wake; the
    # onboarding voice step sends wake_setup, so the script does too.
    @{ action = @{ type = "wake_setup" } },
    @{ wait = @{ connected = $true; timeout = 180 } },
    @{ wait = @{ event = "wake_state:true"; any_time = $true; timeout = 90 } },
    @{ feed = @{ silence = 1.0 } },
    @{ feed = @{ wav = $wav } },
    @{ feed = @{ silence = 5.0 } },
    @{ wait = @{ event = "wake_detected"; any_time = $true; timeout = 10 } },
    @{ wait = @{ event = "wake_ended:true"; any_time = $true; timeout = 30 } },
    @{ wait = @{ event = "task:"; contains = "scroll"; any_time = $true; timeout = 120 } }
)
$scriptPath = Join-Path $work "wake.json"
$script | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 $scriptPath
$trace = Join-Path $work "wake.jsonl"

# The brain gets no key from this shell.
Get-ChildItem env: | Where-Object { $_.Name -like "*_API_KEY" } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:APPDATA = Join-Path $work "appdata"
$env:HEFFY_DEV = "1"
$env:HEFFY_BRAIN_CMD = $Python
$env:PYTHONUTF8 = "1"
$p = Start-Process -FilePath $Heffy -PassThru -WindowStyle Hidden -ArgumentList @(
    "--headless-test", "--fake", "--script", "`"$scriptPath`"", "--out", "`"$trace`"", "--timeout", "400")
if (-not $p.WaitForExit(420000)) { Stop-Process -Id $p.Id -Force; throw "heffy did not finish" }
Select-String -Path $trace -Pattern '"kind":"(event|fed|done)"' | ForEach-Object { $_.Line }
if ($p.ExitCode -ne 0) { throw "wake word e2e failed (trace: $trace)" }
"wake word e2e passed (trace: $trace)"
