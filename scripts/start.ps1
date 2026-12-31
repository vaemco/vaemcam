[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Usb', 'Lan')][string]$Mode,
    [Parameter(Mandatory)][uint32]$InterfaceIndex,
    [Parameter(Mandatory)][string]$Certificate,
    [Parameter(Mandatory)][string]$PrivateKey,
    [string]$Hostname,
    [ValidateRange(1,65535)][int]$Port = 8443
)
$ErrorActionPreference = 'Stop'
$binary = Join-Path $PSScriptRoot '../target/release/vaemcam-diagnostics.exe'
if (-not (Test-Path -LiteralPath $binary)) { throw 'Run scripts/build.ps1 first.' }
$selection = & "$PSScriptRoot/diagnose-usb.ps1" -Mode $Mode -InterfaceIndex $InterfaceIndex -Json | ConvertFrom-Json
if (-not $Hostname) { $Hostname = $selection.address }
$addresses = [Net.Dns]::GetHostAddresses($Hostname)
if ($addresses.Count -ne 1 -or $addresses[0].IPAddressToString -ne $selection.address) {
    throw 'The hostname must resolve exclusively to the selected IPv4 address. Check local DNS.'
}
$bind = "$($selection.address):$Port"
& $binary $Mode $bind $selection.prefixLength $selection.interfaceIndex $Hostname (Resolve-Path -LiteralPath $Certificate).Path (Resolve-Path -LiteralPath $PrivateKey).Path
if ($LASTEXITCODE -ne 0) { throw 'Diagnostic host stopped. Check the bind address and PEM files.' }

