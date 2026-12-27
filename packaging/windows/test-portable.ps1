# Try the portable zip the way a user will: unpack it somewhere empty, run the
# programs a README tells them to run, and check the answers.
#
# Nothing here needs a microphone, a cable or a sound card -- CI has none:
#
#   * `--version` prints the version the zip is named after
#   * `init` writes hushmic.toml into the folder (portable mode works)
#   * `doctor` reports the engine as loaded (the model and ONNX Runtime are in
#     the zip and the right ones)
#   * `selftest` really cleans: the noise floor has to drop (exit code 0)
#   * `clean` turns a generated WAV into a 48 kHz mono float WAV
#   * sha256sums-windows.txt matches the zip it came with
#
# Usage:
#   .\packaging\windows\test-portable.ps1
#   .\packaging\windows\test-portable.ps1 -Zip dist\windows\hushmic-1.2.0-windows-x86_64.zip -Keep
#
[CmdletBinding()]
param(
    # The zip to try. Default: the only hushmic-*-windows-x86_64.zip in dist.
    [string]$Zip,
    # Leave the unpacked folder behind, for a look.
    [switch]$Keep
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$RepoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$Dist = Join-Path $RepoRoot 'dist\windows'

# Run hushmic.exe and keep its output and exit code.
#
# Not `& $Exe ...` directly: the program writes diagnostics (a failed hop, a
# device error) to stderr, and Windows PowerShell 5.1 turns a native program's
# stderr into error records that terminate a script running with
# $ErrorActionPreference = 'Stop'. Both streams are captured, and the exit code
# is the only thing that decides pass or fail.
function Invoke-HushMic {
    param([Parameter(Mandatory = $true)][string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $text = & $Exe @Arguments 2>&1 | ForEach-Object { "$_" }
        return [pscustomobject]@{
            Output = ($text -join [Environment]::NewLine)
            Code   = $LASTEXITCODE
        }
    }
    finally {
        $ErrorActionPreference = $previous
    }
}

# Like Invoke-HushMic, but for a program that is expected to keep running for a
# while and then exit by itself: waits at most $Seconds, then kills it. A window
# that never opens must not hang the job until its timeout.
function Invoke-HushMicTimed {
    param(
        [Parameter(Mandatory = $true)][string[]]$Arguments,
        [int]$Seconds = 120
    )
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    $out = Join-Path $Work ("smoke-" + [Guid]::NewGuid().ToString('n') + ".log")
    $err = "$out.err"
    New-Item -ItemType File -Force -Path $out | Out-Null
    New-Item -ItemType File -Force -Path $err | Out-Null
    try {
        $process = Start-Process -FilePath $Exe -ArgumentList $Arguments -PassThru `
            -RedirectStandardOutput $out -RedirectStandardError $err
        if ($null -eq $process) {
            return [pscustomobject]@{ Output = 'Start-Process returned nothing'; Code = -1 }
        }
        if (-not $process.WaitForExit($Seconds * 1000)) {
            try { $process.Kill() } catch { }
            return [pscustomobject]@{ Output = "timed out after $Seconds s"; Code = -1 }
        }
        # The redirects are pumped by another thread: give them a moment
        # before the files are read, or a short run reads as no output at all.
        Start-Sleep -Milliseconds 250
        $lines = @()
        foreach ($file in @($out, $err)) {
            if (Test-Path -LiteralPath $file) {
                $lines += @(Get-Content -LiteralPath $file -ErrorAction SilentlyContinue)
            }
        }
        $code = $process.ExitCode
        return [pscustomobject]@{
            Output = (($lines | Where-Object { $_ -ne $null }) -join [Environment]::NewLine).Trim()
            Code   = $code
        }
    }
    finally {
        $ErrorActionPreference = $previous
        Remove-Item -LiteralPath $out, $err -ErrorAction SilentlyContinue
    }
}

function Fail([string]$Message) {
    Write-Host "FAIL  $Message" -ForegroundColor Red
    throw $Message
}

function Ok([string]$Message) {
    Write-Host "ok    $Message" -ForegroundColor Green
}

if (-not $Zip) {
    $found = @(Get-ChildItem -LiteralPath $Dist -Filter 'hushmic-*-windows-x86_64.zip' -ErrorAction SilentlyContinue)
    if ($found.Count -eq 0) { Fail "no zip in $Dist; run packaging\windows\build.ps1 first" }
    if ($found.Count -gt 1) {
        $newest = $found | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        Write-Host "note  several zips in $Dist; trying the newest: $($newest.Name)"
        $Zip = $newest.FullName
    }
    else {
        $Zip = $found[0].FullName
    }
}
if (-not (Test-Path -LiteralPath $Zip)) { Fail "no such zip: $Zip" }

Write-Host "Trying $Zip"

# --- the checksums the release ships ----------------------------------------
# Named -windows so a release page can carry both platforms' sums.
$sumsPath = Join-Path (Split-Path -Parent $Zip) 'sha256sums-windows.txt'
if (Test-Path -LiteralPath $sumsPath) {
    $zipHash = (Get-FileHash -LiteralPath $Zip -Algorithm SHA256).Hash.ToLower()
    $zipName = Split-Path -Leaf $Zip
    $listed = Get-Content -LiteralPath $sumsPath |
        Where-Object { $_ -match "\s+$([regex]::Escape($zipName))$" } |
        Select-Object -First 1
    if (-not $listed) { Fail "sha256sums-windows.txt does not list $zipName" }
    if (-not $listed.ToLower().StartsWith($zipHash)) {
        Fail "sha256sums-windows.txt says $listed, the zip is $zipHash"
    }
    Ok "sha256sums-windows.txt matches the zip"
}
else {
    Fail "no sha256sums-windows.txt next to the zip"
}

# --- unpack ----------------------------------------------------------------
$Work = Join-Path ([IO.Path]::GetTempPath()) ("hushmic-portable-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $Work | Out-Null
Expand-Archive -LiteralPath $Zip -DestinationPath $Work -Force

$dirs = @(Get-ChildItem -LiteralPath $Work -Directory)
if ($dirs.Count -ne 1) { Fail "the zip should hold one folder, it holds $($dirs.Count)" }
$Root = $dirs[0].FullName
$Exe = Join-Path $Root 'hushmic.exe'
if (-not (Test-Path -LiteralPath $Exe)) { Fail "no hushmic.exe in $Root" }
if (-not (Test-Path -LiteralPath (Join-Path $Root 'onnxruntime.dll'))) { Fail 'no onnxruntime.dll in the zip' }
if (-not (Test-Path -LiteralPath (Join-Path $Root 'portable.txt'))) { Fail 'no portable.txt in the zip' }
foreach ($model in @('dpdfnet8_48khz_hr', 'dpdfnet2_48khz_hr')) {
    if (-not (Test-Path -LiteralPath (Join-Path $Root "assets\models\$model.onnx"))) {
        Fail "no $model.onnx in the zip"
    }
}
Ok "unpacked to $Root"

# Everything below runs inside the unpacked folder, with no HushMic variables
# from the outside: that is what the user has.
Push-Location $Root
$env:HUSHMIC_MODEL_PATH = $null
$env:HUSHMIC_MODEL_PATH_LIGHT = $null
$env:ORT_DYLIB_PATH = $null
$env:HUSHMIC_CONFIG = $null
$env:HUSHMIC_PORTABLE = $null

try {
    # --- --version ----------------------------------------------------------
    $run = Invoke-HushMic -Arguments @('--version')
    if ($run.Code -ne 0) { Fail "--version exited $($run.Code): $($run.Output)" }
    if ($run.Output -notmatch 'hushmic \d+\.\d+\.\d+') { Fail "--version printed: $($run.Output)" }
    Ok "--version: $($run.Output)"

    # --- init (portable) ----------------------------------------------------
    $config = Join-Path $Root 'hushmic.toml'
    if (Test-Path -LiteralPath $config) { Remove-Item -LiteralPath $config -Force }
    $run = Invoke-HushMic -Arguments @('init')
    if ($run.Code -ne 0) { Fail "init exited $($run.Code): $($run.Output)" }
    if (-not (Test-Path -LiteralPath $config)) { Fail 'init wrote nothing beside the exe (portable mode broken)' }
    Ok "init wrote hushmic.toml into the folder"

    # --- doctor -------------------------------------------------------------
    $run = Invoke-HushMic -Arguments @('doctor')
    Write-Host $run.Output
    if ($run.Output -notmatch 'loaded\s+onnx') {
        Fail "doctor did not load the engine; its report is above (exit $($run.Code))"
    }
    Ok "doctor loaded the engine (exit $($run.Code): 0 with a sound device, 1 without)"

    # --- selftest -----------------------------------------------------------
    $run = Invoke-HushMic -Arguments @('selftest')
    Write-Host $run.Output
    if ($run.Code -ne 0) { Fail "selftest failed (exit $($run.Code))" }
    if ($run.Output -notmatch 'PASS') { Fail 'selftest did not say PASS' }
    Ok 'selftest passed: the noise floor drops'

    # --- the window ---------------------------------------------------------
    # It needs a desktop session and a renderer (Direct3D 12, with WARP when
    # there is no GPU). A CI runner may have neither, so a failure here is
    # reported and not enforced; `cargo test` draws every page of the window
    # with no window at all (gui::tests::every_page_draws), which is where a
    # broken layout actually fails the build. The result goes out as an
    # annotation because the raw log lives somewhere no API will read it.
    $run = Invoke-HushMicTimed -Arguments @('--gui-smoke', '60') -Seconds 120
    $code = if ($null -eq $run.Code) { 'no exit code' } else { "exit $($run.Code)" }
    $text = if ([string]::IsNullOrWhiteSpace($run.Output)) { '(no output)' } else { $run.Output }
    Write-Host "window smoke: $code"
    Write-Host "window smoke output: $text"
    # The evidence is the line the exe prints once it has actually drawn the
    # frames: PowerShell 5.1 hands back no exit code for a process started with
    # redirected streams (it came back empty on the run that first opened the
    # window), so a missing code cannot mean failure - a *wrong* one can.
    if ($text -match 'the window drew 60 frames' -and ($null -eq $run.Code -or $run.Code -eq 0)) {
        Ok 'the window opened, drew 60 frames and closed itself'
        Write-Host "::notice::the window opened, drew 60 frames and closed itself"
    }
    else {
        # One annotation per line: a single annotation would be cut at its
        # first newline, which is how a whole panic message hid last time.
        $says = @("no window in this session ($code)")
        $says += @($text -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 6)
        foreach ($line in $says) { Write-Host "::warning::$line" }
        Write-Host "note  expected on a runner with no desktop; the drawing itself is covered by cargo test" -ForegroundColor Yellow
    }

    # --- clean --------------------------------------------------------------
    $noisy = Join-Path $Work 'noisy.wav'
    $cleaned = Join-Path $Work 'cleaned.wav'
    $rate = 48000
    $frames = $rate * 2
    $dataBytes = $frames * 2
    $fs = [IO.File]::Create($noisy)
    $bw = New-Object IO.BinaryWriter($fs)
    try {
        $bw.Write([Text.Encoding]::ASCII.GetBytes('RIFF'))
        $bw.Write([int](36 + $dataBytes))
        $bw.Write([Text.Encoding]::ASCII.GetBytes('WAVE'))
        $bw.Write([Text.Encoding]::ASCII.GetBytes('fmt '))
        $bw.Write([int]16)
        $bw.Write([int16]1)                 # PCM
        $bw.Write([int16]1)                 # mono
        $bw.Write([int]$rate)
        $bw.Write([int]($rate * 2))         # byte rate
        $bw.Write([int16]2)                 # block align
        $bw.Write([int16]16)                # bits
        $bw.Write([Text.Encoding]::ASCII.GetBytes('data'))
        $bw.Write([int]$dataBytes)
        $rnd = New-Object System.Random(1234)
        for ($i = 0; $i -lt $frames; $i++) {
            $bw.Write([int16]$rnd.Next(-2000, 2000))
        }
    }
    finally {
        $bw.Close()
        $fs.Dispose()
    }

    $run = Invoke-HushMic -Arguments @('clean', $noisy, $cleaned)
    if ($run.Code -ne 0) { Fail "clean exited $($run.Code): $($run.Output)" }
    Write-Host $run.Output
    if (-not (Test-Path -LiteralPath $cleaned)) { Fail 'clean wrote no output' }

    $bytes = [IO.File]::ReadAllBytes($cleaned)
    if ($bytes.Length -lt 44) { Fail 'the cleaned file is too short to be a WAV' }
    $tag = [Text.Encoding]::ASCII.GetString($bytes, 0, 4)
    $format = [BitConverter]::ToUInt16($bytes, 20)
    $channels = [BitConverter]::ToInt16($bytes, 22)
    $outRate = [BitConverter]::ToInt32($bytes, 24)
    $bits = [BitConverter]::ToInt16($bytes, 34)
    if ($tag -ne 'RIFF') { Fail "the output does not start with RIFF ($tag)" }
    # 3 = IEEE float. 0xFFFE = WAVE_FORMAT_EXTENSIBLE, which hound writes for
    # float data; its subformat GUID (first two bytes at offset 44) then says
    # which format it really is, and it must be 3 again.
    $floatFormat = 3
    if ($format -eq 0xFFFE) {
        $sub = [BitConverter]::ToUInt16($bytes, 44)
        if ($sub -ne 3) { Fail "the output is extensible WAV of subformat $sub, expected IEEE float (3)" }
        Ok 'the output is extensible float WAV (subformat 3)'
    }
    elseif ($format -ne $floatFormat) {
        Fail "the output is not float WAV (format $format)"
    }
    if ($channels -ne 1) { Fail "the output has $channels channels, expected mono" }
    if ($outRate -ne 48000) { Fail "the output is $outRate Hz, expected 48000" }
    if ($bits -ne 32) { Fail "the output is $bits-bit, expected 32" }
    Ok "clean wrote a 48 kHz mono float WAV ($($bytes.Length) bytes)"
}
finally {
    Pop-Location
    if (-not $Keep) {
        Remove-Item -LiteralPath $Work -Recurse -Force -ErrorAction SilentlyContinue
    }
    else {
        Write-Host "kept $Work"
    }
}

Write-Host ''
Write-Host 'PASS  the portable zip works' -ForegroundColor Green
