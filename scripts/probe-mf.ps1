[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$source = Join-Path $repoRoot 'native\probe-mf.cpp'
$kitsRoot = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10'
$includeRoot = Join-Path $kitsRoot 'Include'
$libRoot = Join-Path $kitsRoot 'Lib'

if (-not (Test-Path -LiteralPath $source)) { throw "Probe source not found: $source" }
$compiler = Get-Command clang-cl.exe -ErrorAction SilentlyContinue
if (-not $compiler) { throw 'clang-cl.exe is required. Install LLVM and add clang-cl.exe to PATH.' }

$sdkVersion = Get-ChildItem -LiteralPath $includeRoot -Directory |
    Where-Object { Test-Path (Join-Path $_.FullName 'um\mfapi.h') } |
    Sort-Object { [version]$_.Name } -Descending |
    Select-Object -First 1
if (-not $sdkVersion) { throw "A Windows SDK containing mfapi.h was not found under $includeRoot" }

$sdkInclude = $sdkVersion.FullName
$sdkLib = Join-Path $libRoot (Join-Path $sdkVersion.Name 'um\x64')
foreach ($library in 'mfplat.lib', 'mf.lib', 'mfuuid.lib', 'ole32.lib', 'd3d11.lib', 'dxgi.lib', 'dxguid.lib') {
    if (-not (Test-Path -LiteralPath (Join-Path $sdkLib $library))) {
        throw "Required Windows SDK library not found: $(Join-Path $sdkLib $library)"
    }
}

$buildDir = Join-Path ([System.IO.Path]::GetTempPath()) ('vaemcam-mf-probe-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $buildDir | Out-Null
$exe = Join-Path $buildDir 'probe-mf.exe'
try {
    & $compiler.Source /nologo /std:c++17 /EHsc "/I$sdkInclude\um" "/I$sdkInclude\shared" `
        $source "/link" "/LIBPATH:$sdkLib" mfplat.lib mf.lib mfuuid.lib ole32.lib d3d11.lib dxgi.lib dxguid.lib "/OUT:$exe"
    if ($LASTEXITCODE -ne 0) { throw "clang-cl failed with exit code $LASTEXITCODE" }
    Write-Output "Windows SDK: $($sdkVersion.Name)"
    Write-Output "OS build: $([Environment]::OSVersion.Version.Build)"
    & $exe
    if ($LASTEXITCODE -ne 0) { throw "Media Foundation probe failed with exit code $LASTEXITCODE" }
} finally {
    if (Test-Path -LiteralPath $buildDir) {
        $resolvedBuildDir = (Resolve-Path -LiteralPath $buildDir).Path
        $tempRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\') + '\'
        if (-not $resolvedBuildDir.StartsWith($tempRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing to remove a path outside the temporary directory: $resolvedBuildDir"
        }
        Remove-Item -LiteralPath $resolvedBuildDir -Recurse -Force
    }
}
