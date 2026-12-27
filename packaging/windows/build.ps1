# Build the HushMic for Windows portable zip.
#
# Produces, from a fresh checkout, with only Rust and network access:
#
#   dist\windows\hushmic-<version>-windows-x86_64\      (the portable folder)
#   dist\windows\hushmic-<version>-windows-x86_64.zip   (that folder, zipped)
#   dist\windows\sha256sums-windows.txt                 (over both + assets)
#
# What goes in the zip is everything the program needs at run time -- the exe,
# ONNX Runtime, the two DPDFNet models -- because a portable release has no
# installer to put them anywhere else. The models and ONNX Runtime are fetched
# here, pinned by sha256, and NOT committed: see .gitignore.
#
# Portable mode is on: the zip ships portable.txt, so settings stay in the
# folder instead of %APPDATA%.
#
# Usage:
#   .\packaging\windows\build.ps1
#   .\packaging\windows\build.ps1 -SkipProvision     # reuse .build-tools
#
[CmdletBinding()]
param(
    # Skip the downloads and reuse whatever .build-tools already holds.
    [switch]$SkipProvision
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
# Progress bars on a 77 MB download are noise in a CI log, and slow.
$ProgressPreference = 'SilentlyContinue'

# No trap that calls `exit`: an exit ends the PowerShell process immediately,
# which truncates the log this script is tee'd into *before* the error text is
# written -- the failure would be invisible. Errors propagate to the caller
# (CI's step appends them to the log), and a standalone run prints them red.


$RepoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$CrateDir = Join-Path $RepoRoot 'crates\hushmic-windows'

# --- pinned supply chain -----------------------------------------------------
# ONNX Runtime: the CPU build for x64. The sha256 is the one GitHub reports for
# the asset itself, so a replaced or truncated download stops the build here
# rather than shipping.
$OrtVersion = '1.27.0'
$OrtZip = "onnxruntime-win-x64-$OrtVersion.zip"
$OrtUrl = "https://github.com/microsoft/onnxruntime/releases/download/v$OrtVersion/$OrtZip"
$OrtSha256 = 'c5c81710938e68079ff1a192b04897faabe4b43830d48f39f27ecd4e16138bfc'

# The DPDFNet models, from the release that carries them. Their hashes are the
# same pins scripts/setup-assets.sh uses for the Linux build, so both platforms
# run byte-identical models.
$ModelRelease = 'v1.1.0'
$ModelUrl = "https://github.com/Fovty/hushmic/releases/download/$ModelRelease"
$Models = [ordered]@{
    'dpdfnet8_48khz_hr' = '7b3afbb260a08fe9af3d16e3bda992971be1e7e951d1dee7c2d235f5c43f5631'
    'dpdfnet2_48khz_hr' = '7f0575a5cec0ba4ffd8f8bd657e06d007e4ccdd955d76faab922b9d3291dc14b'
}

# --- helpers -----------------------------------------------------------------
function Write-Step([string]$Text) {
    Write-Host ''
    Write-Host "== $Text"
}

# Download to $Destination and refuse anything whose sha256 is not the pin.
# An already-present file is verified rather than trusted (a torn copy from an
# interrupted run must not sit there looking fine forever).
#
# Fetched with curl.exe (it ships with Windows 10 and later, follows release
# assets' redirects and retries), then WebClient if that fails. Every failure
# says what happened: this runs on a runner whose console log is the only
# debugging surface.
function Get-PinnedFile {
    param(
        [Parameter(Mandatory = $true)][string]$Url,
        [Parameter(Mandatory = $true)][string]$Destination,
        [Parameter(Mandatory = $true)][string]$Sha256,
        [string]$Label
    )
    if (-not $Label) { $Label = Split-Path -Leaf $Destination }
    $expectedName = $Label

    if (Test-Path -LiteralPath $Destination) {
        $have = (Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash
        if ($have -ieq $Sha256) {
            Write-Host "   cached  $Label"
            return
        }
        Write-Host "   $Label is there but does not match its pin; fetching again"
        Remove-Item -LiteralPath $Destination -Force
    }

    Write-Host "   fetching $Label"
    Write-Host "            $Url"
    $partial = "$Destination.part"
    if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }

    $script:ExpectedName = $expectedName
    $fetched = $false
    for ($attempt = 1; $attempt -le 3 -and -not $fetched; $attempt++) {
        if ($attempt -gt 1) {
            Write-Host "   attempt $attempt"
            Start-Sleep -Seconds 2
        }
        if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }

        $curl = Get-Command curl.exe -ErrorAction SilentlyContinue
        if ($curl) {
            Write-Host "   curl.exe ($($curl.Source))"
            # Start-Process, not `& curl.exe`: curl writes its progress meter
            # -L: release assets answer 302 to a CDN; without it curl writes
            # the empty redirect body and exits 0.
            # to stderr, and Windows PowerShell 5.1 turns a native program's
            # stderr into error records that terminate the script under
            # $ErrorActionPreference = 'Stop'. -sS silences the meter and keeps
            # real errors; redirecting the streams keeps the exit code the only
            # signal.
            $errFile = "$partial.err"
            $outFile = "$partial.out"
            $curlArgs = @(
                '-fsSL', '--retry', '2', '--retry-delay', '2', '--connect-timeout', '30',
                '--write-out', ('"' + '%{http_code} %{size_download} %{content_type}' + '"'),
                '-o', ('"' + $partial + '"'), ('"' + $Url + '"')
            )
            $proc = Start-Process -FilePath $curl.Source -ArgumentList $curlArgs `
                -NoNewWindow -Wait -PassThru `
                -RedirectStandardError $errFile -RedirectStandardOutput $outFile
            if ($proc.ExitCode -eq 0 -and (Test-Path -LiteralPath $partial)) {
                if (Test-Path -LiteralPath $outFile) {
                    Write-Host "   curl says: $((Get-Content -LiteralPath $outFile -Raw).Trim())"
                }
                Remove-Item -LiteralPath $errFile, $outFile -Force -ErrorAction SilentlyContinue
                $fetched = $true
                break
            }
            $detail = ''
            if (Test-Path -LiteralPath $errFile) {
                $detail = (Get-Content -LiteralPath $errFile -Raw).Trim()
                Remove-Item -LiteralPath $errFile -Force -ErrorAction SilentlyContinue
            }
            if (Test-Path -LiteralPath $outFile) {
                Remove-Item -LiteralPath $outFile -Force -ErrorAction SilentlyContinue
            }
            Write-Host "   curl.exe failed with exit code $($proc.ExitCode): $detail"
        }
        else {
            Write-Host '   curl.exe: not on this machine'
        }

        Write-Host '   gh release download'
        $gh = Get-Command gh -ErrorAction SilentlyContinue
        if ($gh -and $Env:GH_TOKEN) {
            if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }
            $previous = $ErrorActionPreference
            $ErrorActionPreference = 'Continue'
            try {
                & $gh.Source release download $script:ModelRelease --repo Fovty/hushmic `
                    --pattern $script:ExpectedName --output $partial --clobber
            }
            finally {
                $ErrorActionPreference = $previous
            }
            if ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $partial)) {
                $fetched = $true
                break
            }
            Write-Host "   gh release download failed with exit code $LASTEXITCODE"
        }
        else {
            Write-Host '   gh: not available'
        }

        Write-Host '   WebClient'
        $client = New-Object System.Net.WebClient
        try {
            $client.Headers.Add('User-Agent', 'hushmic-build')
            $client.DownloadFile($Url, $partial)
            if (Test-Path -LiteralPath $partial) { $fetched = $true }
        }
        catch {
            $why = $_.Exception.Message
            if ($_.Exception.InnerException) {
                $why = "$why / $($_.Exception.InnerException.Message)"
            }
            Write-Host "   WebClient failed: $why"
        }
        finally {
            $client.Dispose()
        }
    }

    if (-not $fetched) {
        throw "download failed for $Url"
    }

    $got = (Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash
    if ($got -ine $Sha256) {
        $bytes = [IO.File]::ReadAllBytes($partial)
        $head = ''
        foreach ($b in ($bytes | Select-Object -First 12)) { $head += ('{0:x2}' -f $b) }
        $size = $bytes.Length
        Remove-Item -LiteralPath $partial -Force
        Write-Host "   $Label does not match its pinned sha256: expected $Sha256, got $got, $size bytes, starts $head"
        throw "$Label does not match its pinned sha256 (got $got, $size bytes, starts $head)"
    }
    Move-Item -LiteralPath $partial -Destination $Destination -Force
    Write-Host "   ok      $Label"
}

# The port's own version, from the crate that is built - not the Linux
# workspace's, which is a different product with its own releases (1.2.0 here is
# the port with a window; the Linux app is still 1.1.0).
function Get-PortVersion {
    $manifest = Join-Path $CrateDir 'Cargo.toml'
    $line = Select-String -LiteralPath $manifest `
        -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $line) { throw "cannot read the version from $manifest" }
    return $line.Matches[0].Groups[1].Value
}

# --- versions and folders ----------------------------------------------------
$Version = Get-PortVersion
$Name = "hushmic-$Version-windows-x86_64"
$Dist = Join-Path $RepoRoot 'dist\windows'
$Stage = Join-Path $Dist $Name
$Tools = Join-Path $RepoRoot '.build-tools'
$ModelsDir = Join-Path $RepoRoot 'assets\models'
$OrtDir = Join-Path $Tools "onnxruntime-win-x64-$OrtVersion"

Write-Host "HushMic $Version for Windows"
Write-Host "  repo  $RepoRoot"
Write-Host "  out   $Dist"

New-Item -ItemType Directory -Force -Path $Dist, $Tools, $ModelsDir | Out-Null

# TLS 1.2: Windows PowerShell 5.1 still defaults to older protocols on some
# machines, and GitHub answers nothing else.
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
}
catch {
    Write-Host '   (could not raise the TLS version; hoping the default works)'
}

if (-not $SkipProvision) {
    Write-Step 'Models'
    foreach ($model in $Models.Keys) {
        $pin = $Models[$model]
        Get-PinnedFile -Url "$ModelUrl/$model.onnx" `
            -Destination (Join-Path $ModelsDir "$model.onnx") `
            -Sha256 $pin
    }

    Write-Step 'ONNX Runtime'
    $ortZipPath = Join-Path $Tools $OrtZip
    Get-PinnedFile -Url $OrtUrl -Destination $ortZipPath -Sha256 $OrtSha256

    if (-not (Test-Path -LiteralPath (Join-Path $OrtDir 'onnxruntime.dll'))) {
        Write-Host "   unpacking $OrtZip"
        $unpack = Join-Path $Tools 'ort-unpack'
        if (Test-Path -LiteralPath $unpack) { Remove-Item -LiteralPath $unpack -Recurse -Force }
        Expand-Archive -LiteralPath $ortZipPath -DestinationPath $unpack -Force
        $dll = Get-ChildItem -LiteralPath $unpack -Recurse -Filter 'onnxruntime.dll' |
            Select-Object -First 1
        if (-not $dll) { throw "no onnxruntime.dll inside $OrtZip" }
        New-Item -ItemType Directory -Force -Path $OrtDir | Out-Null
        Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $OrtDir 'onnxruntime.dll') -Force
        Remove-Item -LiteralPath $unpack -Recurse -Force
    }
    else {
        Write-Host '   cached  onnxruntime.dll'
    }
}

$OrtDll = Join-Path $OrtDir 'onnxruntime.dll'
if (-not (Test-Path -LiteralPath $OrtDll)) {
    throw "ONNX Runtime is not provisioned ($OrtDll); run without -SkipProvision"
}
foreach ($model in $Models.Keys) {
    $modelFile = Join-Path $ModelsDir "$model.onnx"
    if (-not (Test-Path -LiteralPath $modelFile)) {
        throw "model $modelFile is missing; run without -SkipProvision"
    }
}

# --- build -------------------------------------------------------------------
Write-Step 'cargo build --release (crates\hushmic-windows)'
Push-Location $RepoRoot
try {
    $env:CARGO_TERM_COLOR = 'never'
    # cargo writes its progress to stderr, and Windows PowerShell 5.1 turns a
    # native program's stderr into error records that terminate the script
    # under $ErrorActionPreference = 'Stop'. So: let it print, then judge by
    # the exit code alone.
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & cargo build --release --manifest-path (Join-Path $CrateDir 'Cargo.toml')
    }
    finally {
        $ErrorActionPreference = $previous
    }
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
}
finally {
    Pop-Location
}

$Exe = Join-Path $CrateDir 'target\release\hushmic.exe'
if (-not (Test-Path -LiteralPath $Exe)) { throw "cargo did not produce $Exe" }

# --- stage the portable folder ----------------------------------------------
Write-Step "Staging $Name"
if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $Stage 'assets\models') | Out-Null

Copy-Item -LiteralPath $Exe -Destination $Stage
Copy-Item -LiteralPath $OrtDll -Destination $Stage
foreach ($model in $Models.Keys) {
    Copy-Item -LiteralPath (Join-Path $ModelsDir "$model.onnx") `
        -Destination (Join-Path $Stage "assets\models\$model.onnx")
}
Copy-Item -LiteralPath (Join-Path $RepoRoot 'LICENSE-MIT') -Destination $Stage
Copy-Item -LiteralPath (Join-Path $RepoRoot 'LICENSE-APACHE') -Destination $Stage

$Readme = Join-Path $PSScriptRoot 'README-portable.txt'
if (Test-Path -LiteralPath $Readme) {
    Copy-Item -LiteralPath $Readme -Destination (Join-Path $Stage 'README.txt')
}

# The marker the app looks for: with it, settings live in this folder.
Set-Content -LiteralPath (Join-Path $Stage 'portable.txt') -Encoding ASCII -Value @"
HushMic $Version for Windows, portable.
Settings stay in this folder (hushmic.toml); delete the folder to remove.
"@

# --- zip and checksums -------------------------------------------------------
Write-Step 'Zipping'
$Zip = Join-Path $Dist "$Name.zip"
if (Test-Path -LiteralPath $Zip) { Remove-Item -LiteralPath $Zip -Force }
Compress-Archive -Path $Stage -DestinationPath $Zip -CompressionLevel Optimal

$Sums = Join-Path $Dist 'sha256sums-windows.txt'
$lines = New-Object System.Collections.Generic.List[string]
$sumTargets = @($Zip, (Join-Path $Stage 'hushmic.exe'), (Join-Path $Stage 'onnxruntime.dll'))
foreach ($model in $Models.Keys) {
    $sumTargets += (Join-Path $Stage "assets\models\$model.onnx")
}
foreach ($file in $sumTargets) {
    $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLower()
    $lines.Add("$hash  $(Split-Path -Leaf $file)")
}
Set-Content -LiteralPath $Sums -Encoding ASCII -Value $lines

# --- what the user gets ------------------------------------------------------
$zipSize = [math]::Round((Get-Item -LiteralPath $Zip).Length / 1MB, 1)
Write-Step 'Done'
Write-Host "  $Zip  ($zipSize MB)"
Write-Host "  $Sums"
Write-Host ''
Write-Host '  Next: .\packaging\windows\test-portable.ps1   (unpacks and runs it)'
