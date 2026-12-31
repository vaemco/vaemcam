$ErrorActionPreference = 'Stop'
$scriptPath = Join-Path (Split-Path $PSScriptRoot -Parent) 'scripts/diagnose-usb.ps1'

$inventory = & $scriptPath -Inventory | ConvertFrom-Json
$probe = & "$PSScriptRoot/../scripts/probe-usb-paths.ps1" | ConvertFrom-Json
if (-not $probe.mux.status) { throw 'Missing mux result.' }
foreach ($adapter in $probe.appleInterfaces) {
    $device = @($probe.appleFunctions | Where-Object functionId -eq $adapter.functionId)
    if ($device.Count -eq 1 -and $device[0].descriptor -eq 'Valeria') {
        $record = $inventory.adapters | Where-Object InterfaceIndex -eq $adapter.interfaceIndex
        if ($record -and $record.Kind -ne 'AppleAV') { throw 'Valeria is not a network transport.' }
    }
}

# Invalid explicit selection must fail instead of silently choosing another adapter.
$failedAsExpected = $false
try {
    & $scriptPath -Mode Usb -InterfaceIndex ([uint32]4294967295) -Json | Out-Null
} catch {
    if ($_.Exception.Message -match 'not an active Usb adapter') { $failedAsExpected = $true }
    else { throw }
}
if (-not $failedAsExpected) { throw 'Invalid USB adapter selection did not fail.' }

# LAN selection is optional on a particular machine, but when present its JSON contract must be stable.
$addressedIndexes = @(Get-NetIPAddress -AddressFamily IPv4 | Where-Object {
    $_.AddressState -eq 'Preferred' -and $_.IPAddress -notlike '169.254.*' -and $_.IPAddress -ne '0.0.0.0'
} | Select-Object -ExpandProperty InterfaceIndex -Unique)
$lanCandidates = @(Get-NetAdapter | Where-Object {
    $_.Status -eq 'Up' -and "$($_.Name) $($_.InterfaceDescription)" -match '(?i)ethernet|gigabit|10gbe|2\.5gbe|network connection'
} | Where-Object { $addressedIndexes -contains $_.ifIndex } | ForEach-Object { $_.ifIndex })
if ($lanCandidates.Count -gt 0) {
    $json = & $scriptPath -Mode Lan -InterfaceIndex ([uint32]$lanCandidates[0]) -Json
    $selection = $json | ConvertFrom-Json
    foreach ($property in @('address', 'prefixLength', 'interfaceIndex')) {
        if ($null -eq $selection.$property) { throw "JSON selection omitted $property." }
    }
    if ([uint32]$selection.interfaceIndex -ne [uint32]$lanCandidates[0]) { throw 'JSON selection returned a different interface.' }
}

Write-Output 'USB diagnostics checks passed.'
