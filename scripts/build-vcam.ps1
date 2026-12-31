[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$src = Join-Path $root 'native\vcam'
$assets = Join-Path $root 'assets'
$out = Join-Path $root 'target\release'
$build = Join-Path $root 'target\vcam'
New-Item -ItemType Directory -Force -Path $build,$out | Out-Null

function Find-Compiler {
    $cl = Get-Command cl.exe -ErrorAction SilentlyContinue
    if ($cl) { return $cl.Source }
    $clangCl = Get-Command clang-cl.exe -ErrorAction SilentlyContinue
    if ($clangCl) { return $clangCl.Source }
    $fallback = Join-Path $env:ProgramFiles 'LLVM\bin\clang-cl.exe'
    if (Test-Path -LiteralPath $fallback) { return $fallback }
    throw 'No C++ compiler found. Run from a Visual Studio Developer Prompt (cl.exe) or install LLVM (clang-cl.exe).'
}

function Find-ResourceCompiler {
    $cmd = Get-Command rc.exe -ErrorAction SilentlyContinue
    if ($cmd) { return @{ Path = $cmd.Source; Kind = 'rc' } }

    $kitsBin = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    if (Test-Path -LiteralPath $kitsBin) {
        $rc = Get-ChildItem -LiteralPath $kitsBin -Recurse -Filter 'rc.exe' -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\rc\.exe$' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($rc) { return @{ Path = $rc.FullName; Kind = 'rc' } }
    }

    $llvmRc = Get-Command llvm-rc.exe -ErrorAction SilentlyContinue
    if ($llvmRc) { return @{ Path = $llvmRc.Source; Kind = 'llvm-rc' } }
    $llvmFallback = Join-Path $env:ProgramFiles 'LLVM\bin\llvm-rc.exe'
    if (Test-Path -LiteralPath $llvmFallback) { return @{ Path = $llvmFallback; Kind = 'llvm-rc' } }

    throw 'No Windows resource compiler (rc.exe or llvm-rc.exe) found.'
}

$compiler = Find-Compiler
Write-Output "Using C++ compiler: $compiler"
$resCompiler = Find-ResourceCompiler

function Build-CameraBinary([string]$Source, [string]$File, [string[]]$Flags, [string[]]$ExtraInputs = @()) {
    & $compiler /nologo /std:c++17 /EHsc /O2 /MT /W4 /guard:cf /DUNICODE /D_UNICODE @Flags "$src\$Source" @ExtraInputs "/Fe:$File" /link /guard:cf mfplat.lib mf.lib mfuuid.lib ole32.lib mfsensorgroup.lib mfreadwrite.lib strmiids.lib runtimeobject.lib
    if ($LASTEXITCODE) { throw "Compilation failed for $Source" }
}

Push-Location $build
try {
    $cameraRes = Join-Path $build 'camera.res'
    $cameraRc = Join-Path $src 'camera.rc'
    if ($resCompiler.Kind -eq 'rc') {
        & $resCompiler.Path /nologo /i $assets /fo $cameraRes $cameraRc
    } else {
        & $resCompiler.Path /I $assets /FO $cameraRes $cameraRc
    }
    if ($LASTEXITCODE) { throw 'Resource compilation failed for camera.rc' }

    Build-CameraBinary 'manage.cpp' "$out\vaemcam-camera.exe" @() @($cameraRes)
    Build-CameraBinary 'source.cpp' "$out\vaemcam-source.dll" @('/LD')
    Build-CameraBinary 'test.cpp' "$build\selftest.exe" @('/DVAEMCAM_TEST')
    & "$build\selftest.exe"
    if ($LASTEXITCODE) { throw 'Virtual camera self-test failed' }
} finally {
    Pop-Location
}
