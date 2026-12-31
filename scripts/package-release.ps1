[CmdletBinding()]
param(
    [string]$Version = '0.2.0-pre-alpha',
    [switch]$SkipBuild,
    [switch]$RequireInstaller
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$releaseDir = Join-Path $root 'target\release'
$distDir = Join-Path $root 'dist'
$stagingDir = Join-Path $distDir "vaemCam-$Version-windows-x64-portable"
$zipPath = Join-Path $distDir "vaemCam-$Version-windows-x64-portable.zip"
$installerBase = "vaemCam-$Version-windows-x64-setup"
$issPath = Join-Path $root 'installer\vaemcam.iss'

function Get-Sha256Hex([string]$FilePath) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($FilePath)
    try {
        $hash = $sha.ComputeHash($stream)
        return ([System.BitConverter]::ToString($hash)).Replace('-', '').ToLowerInvariant()
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Find-Iscc {
    $cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($candidate in @(
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
    )) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) { return $candidate }
    }
    return $null
}

Push-Location $root
try {
    if (-not $SkipBuild) {
        & (Join-Path $PSScriptRoot 'build.ps1')
    }

    $required = @(
        (Join-Path $releaseDir 'vaemcam.exe'),
        (Join-Path $releaseDir 'vaemcam-camera.exe'),
        (Join-Path $releaseDir 'vaemcam-source.dll'),
        (Join-Path $root 'native\vcam\register.ps1'),
        (Join-Path $root 'LICENSE'),
        (Join-Path $root 'THIRD_PARTY_NOTICES.md'),
        (Join-Path $root 'README.md')
    )
    foreach ($file in $required) {
        if (-not (Test-Path -LiteralPath $file)) {
            throw "Required release input missing: $file"
        }
    }

    if (Test-Path -LiteralPath $distDir) {
        Remove-Item -LiteralPath $distDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $stagingDir | Out-Null

    foreach ($file in $required) {
        Copy-Item -LiteralPath $file -Destination $stagingDir -Force
    }

    Compress-Archive -Path (Join-Path $stagingDir '*') -DestinationPath $zipPath -CompressionLevel Optimal -Force
    Remove-Item -LiteralPath $stagingDir -Recurse -Force
    Write-Output "Created portable archive: $zipPath"

    $iscc = Find-Iscc
    if ($iscc) {
        & $iscc "/DAppVersion=$Version" "/DOutputBaseFilename=$installerBase" $issPath
        if ($LASTEXITCODE -ne 0) {
            throw "Inno Setup compiler failed with exit code $LASTEXITCODE"
        }
        Write-Output "Created installer: $(Join-Path $distDir "$installerBase.exe")"
    } elseif ($RequireInstaller) {
        throw 'Inno Setup 6 (ISCC.exe) is required to build the Windows installer.'
    } else {
        Write-Warning 'Inno Setup 6 (ISCC.exe) not found locally; skipped installer build. CI builds the installer on windows-latest.'
    }

    $artifacts = Get-ChildItem -LiteralPath $distDir -File | Sort-Object Name
    $sumLines = foreach ($artifact in $artifacts) {
        $digest = Get-Sha256Hex $artifact.FullName
        "$digest  $($artifact.Name)"
    }
    $sumsPath = Join-Path $distDir 'SHA256SUMS.txt'
    [System.IO.File]::WriteAllLines($sumsPath, $sumLines, [System.Text.UTF8Encoding]::new($false))
    Write-Output "Wrote checksums: $sumsPath"
} finally {
    Pop-Location
}
