[CmdletBinding()]
param(
    [ValidateSet('Usb', 'Lan')]
    [string] $Mode = 'Usb',
    [uint32] $InterfaceIndex,
    [switch] $Json, [switch] $Inventory,
    [string] $PeerAddress
)

$ErrorActionPreference = 'Stop'

function Get-AdapterKind {
    param([Parameter(Mandatory)] $Adapter)

    $description = [string]$Adapter.InterfaceDescription
    $name = [string]$Adapter.Name
    if ($Adapter.PnPDeviceID -match '^USB\\VID_05AC') {
        # A stale Ethernet binding can actually point to the QuickTime AV function.
        $properties = Get-PnpDeviceProperty -InstanceId $Adapter.PnPDeviceID -KeyName @(
            'DEVPKEY_Device_BusReportedDeviceDesc', 'DEVPKEY_Device_CompatibleIds'
        ) -ErrorAction SilentlyContinue
        $descriptor = ($properties | Where-Object KeyName -eq 'DEVPKEY_Device_BusReportedDeviceDesc').Data
        $ids = ($properties | Where-Object KeyName -eq 'DEVPKEY_Device_CompatibleIds').Data
        if ($descriptor -eq 'Valeria' -or ($ids -join ' ') -match 'Class_ff&SubClass_2a') { return 'AppleAV' }
        if (($ids -join ' ') -match 'Class_02&SubClass_0d' -or $description -match 'Apple Mobile Device Ethernet|Apple iPhone') { return 'Usb' }
        return 'Other'
    }
    if ("$description $name" -match '(?i)wi.?fi|wireless|802\.11') { return 'Wifi' }
    if ("$description $name" -match '(?i)ethernet|gigabit|10gbe|2\.5gbe|network connection') { return 'Lan' }
    return 'Other'
}

$adapters = @(Get-NetAdapter -ErrorAction Stop)
$addresses = @(Get-NetIPAddress -AddressFamily IPv4 -ErrorAction Stop | Where-Object {
    $_.AddressState -eq 'Preferred' -and $_.IPAddress -notlike '169.254.*' -and $_.IPAddress -ne '0.0.0.0'
})
$routes = @(Get-NetRoute -AddressFamily IPv4 -ErrorAction Stop)

$records = foreach ($adapter in $adapters) {
    $adapterAddresses = @($addresses | Where-Object InterfaceIndex -eq $adapter.ifIndex)
    $adapterRoutes = @($routes | Where-Object InterfaceIndex -eq $adapter.ifIndex)
    [pscustomobject]@{
        Name = $adapter.Name
        Description = $adapter.InterfaceDescription
        InterfaceIndex = [uint32]$adapter.ifIndex
        Status = [string]$adapter.Status
        Kind = Get-AdapterKind $adapter
        Addresses = @($adapterAddresses | ForEach-Object {
            [pscustomobject]@{ address = $_.IPAddress; prefixLength = [int]$_.PrefixLength; interfaceIndex = [uint32]$_.InterfaceIndex }
        })
        Routes = @($adapterRoutes | ForEach-Object {
            [pscustomobject]@{ destinationPrefix = $_.DestinationPrefix; nextHop = $_.NextHop; routeMetric = $_.RouteMetric; interfaceMetric = $_.InterfaceMetric }
        })
    }
}

if ($Inventory) {
    $devices = @(Get-PnpDevice -PresentOnly | Where-Object {
        $_.FriendlyName -match 'Apple Mobile Device|Apple iPhone'
    } | ForEach-Object {
        $code = Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_ProblemCode -ErrorAction SilentlyContinue
        [pscustomobject]@{name=$_.FriendlyName; status=[string]$_.Status; problem=[string]$_.Problem; code=$code.Data}
    })
    [pscustomobject]@{appleDevices=$devices; adapters=@($records)} | ConvertTo-Json -Depth 8
    return
}
$wantedKind = $Mode
$candidates = @($records | Where-Object { ($_.Kind -eq $wantedKind -or ($Mode -eq 'Lan' -and $_.Kind -eq 'Wifi')) -and $_.Status -eq 'Up' -and $_.Addresses.Count -gt 0 })
if ($PSBoundParameters.ContainsKey('InterfaceIndex')) {
    $selected = @($candidates | Where-Object InterfaceIndex -eq $InterfaceIndex)
    if ($selected.Count -ne 1) {
        throw "Interface index $InterfaceIndex is not an active $Mode adapter with an IPv4 address. Run with -Inventory to inspect detected adapters."
    }
    $selected = $selected[0]
} else {
    if ($candidates.Count -ne 1) {
        $found = if ($candidates.Count -eq 0) { 'none' } else { $candidates.Count }
        throw "Expected exactly one active $Mode adapter with an IPv4 address, found $found. Run with -Inventory to check Apple device errors and pass -InterfaceIndex explicitly."
    }
    $selected = $candidates[0]
}

$selectedAddress = $selected.Addresses[0]
$result = [pscustomobject]@{
    address = $selectedAddress.address
    prefixLength = $selectedAddress.prefixLength
    interfaceIndex = $selected.InterfaceIndex
}

if ($Json) {
    $result | ConvertTo-Json -Compress -Depth 5
    return
}

$defaultRoutes = @($selected.Routes | Where-Object destinationPrefix -eq '0.0.0.0/0')
$routeEvidence = 'No IPv4 default route on selected interface.'
if ($defaultRoutes.Count -gt 0) {
    $routeEvidence = 'IPv4 default route exists on selected interface: ' + (($defaultRoutes | ForEach-Object { "next hop $($_.nextHop), metric $($_.routeMetric)" }) -join '; ')
}

$probe = $null
if ($PeerAddress) {
    $bestRoute = Find-NetRoute -RemoteIPAddress $PeerAddress -ErrorAction SilentlyContinue
    $routeInterface = $null
    if ($bestRoute) { $routeInterface = [uint32]$bestRoute[0].InterfaceIndex }
    $probe = [pscustomobject]@{
        peerAddress = $PeerAddress
        routeInterfaceIndex = $routeInterface
        routeUsesSelectedInterface = ($routeInterface -eq $selected.InterfaceIndex)
        ping = $null
        note = 'The route lookup identifies Windows route selection. ICMP response or interface counters do not prove which physical link carried application packets.'
    }
    try {
        $reply = Test-Connection -TargetName $PeerAddress -Count 1 -ErrorAction Stop | Select-Object -First 1
        $probe.ping = [pscustomobject]@{ success = $true; roundTripTimeMs = $reply.Latency }
    } catch {
        $probe.ping = [pscustomobject]@{ success = $false; roundTripTimeMs = $null }
    }
}

[pscustomobject]@{
    mode = $Mode
    selected = $result
    adapter = [pscustomobject]@{ name = $selected.Name; description = $selected.Description; status = $selected.Status }
    adapters = @($records)
    routeEvidence = $routeEvidence
    peerProbe = $probe
    limitations = @(
        'Adapter names and descriptions are heuristics. Confirm the selected interface against the connected device and its address.',
        'Route selection and ping are not packet capture. They cannot establish that Safari or WebRTC packets traversed USB.',
        'To prove packet path, capture traffic while generating a known peer flow and compare packet counters or use a capture driver. This script installs nothing and changes no network settings.'
    )
} | ConvertTo-Json -Depth 8

