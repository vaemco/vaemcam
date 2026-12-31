#Requires -RunAsAdministrator
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('install','remove')][string]$Action)

$ErrorActionPreference = 'Stop'
if (-not [Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell.' }
$path = Join-Path $env:ProgramFiles 'vaemCam'
$dll = Join-Path $path 'vaemcam-source.dll'
$key = 'HKLM:\SOFTWARE\Classes\CLSID\{92f4d485-1942-4f24-b1f3-627c6e69c421}'
$server = "$key\InprocServer32"
if (Test-Path -LiteralPath $key) {
    if (!(Test-Path -LiteralPath $server) -or (Get-Item -LiteralPath $server).GetValue('') -ne $dll) {
        throw 'COM class already exists with a different owner.'
    }
}
foreach ($item in $path,$dll) {
    if ((Test-Path -LiteralPath $item) -and ((Get-Item -LiteralPath $item -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected reparse point at $item"
    }
}
$frameServer = Get-Service -Name FrameServer -ErrorAction SilentlyContinue
$restartFrameServer = $false
if ($frameServer -and $frameServer.Status -eq 'Running') {
    $restartFrameServer = $true
    Stop-Service -Name FrameServer -Force
    $frameServer.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(5))
}
try {
    if ($Action -eq 'install') {
        $portableSource = Join-Path $PSScriptRoot 'vaemcam-source.dll'
        $repoSource = Join-Path $PSScriptRoot '..\..\target\release\vaemcam-source.dll'
        if (Test-Path -LiteralPath $portableSource) {
            $source = (Resolve-Path -LiteralPath $portableSource).Path
        } elseif (Test-Path -LiteralPath $repoSource) {
            $source = (Resolve-Path -LiteralPath $repoSource).Path
        } else {
            throw 'vaemcam-source.dll not found beside register.ps1 or under target\release.'
        }
        if (!(Test-Path -LiteralPath $path)) { New-Item -ItemType Directory -Path $path | Out-Null }
        Copy-Item -LiteralPath $source -Destination $dll -Force
        if (!(Test-Path -LiteralPath $key)) { New-Item -Path $key | Out-Null }
        if (!(Test-Path -LiteralPath $server)) { New-Item -Path $server | Out-Null }
        Set-Item -LiteralPath $server -Value $dll
        New-ItemProperty -LiteralPath $server -Name ThreadingModel -PropertyType String -Value Both -Force | Out-Null
    } else {
        if (Test-Path -LiteralPath $server) { Remove-Item -LiteralPath $server }
        if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key }
        if (Test-Path -LiteralPath $dll) { Remove-Item -LiteralPath $dll }
        if ((Test-Path -LiteralPath $path) -and !(Get-ChildItem -LiteralPath $path -Force)) {
            Remove-Item -LiteralPath $path
        }
    }
} finally {
    if ($Action -eq 'install' -and $restartFrameServer) {
        Start-Service -Name FrameServer -ErrorAction SilentlyContinue
    }
}
Write-Output "vaemCam COM $Action complete."
