#requires -Version 7.2
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
function Get-MuxCounts {
    # Query the existing local Apple daemon without starting any device service.
    $client = [Net.Sockets.TcpClient]::new()
    try {
        $client.ConnectAsync('127.0.0.1',27015).WaitAsync([TimeSpan]::FromSeconds(3)).GetAwaiter().GetResult() | Out-Null
        $stream = $client.GetStream()
        $stream.ReadTimeout = 3000
        $stream.WriteTimeout = 3000
        $query = [Text.Encoding]::UTF8.GetBytes(
            '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>' +
            '<key>MessageType</key><string>ListDevices</string>' +
            '<key>ProgName</key><string>vaemCam</string>' +
            '<key>ClientVersionString</key><string>vaemCam-0.1</string>' +
            '<key>kLibUSBMuxVersion</key><integer>3</integer></dict></plist>')
        $writer = [IO.BinaryWriter]::new($stream)
        # Little-endian total length, protocol version, plist message type and tag.
        foreach ($field in @(($query.Length + 16), 1, 8, 1)) { $writer.Write([int]$field) }
        $writer.Write($query)
        $writer.Flush()
        $reader = [IO.BinaryReader]::new($stream)
        $length = $reader.ReadUInt32()
        if ($length -le 16 -or $length -gt 1048576 -or $reader.ReadUInt32() -ne 1 -or
            $reader.ReadUInt32() -ne 8 -or $reader.ReadUInt32() -ne 1) { throw 'Invalid mux header' }
        $payload = $reader.ReadBytes($length - 16)
        if ($payload.Length -ne $length - 16) { throw 'Short mux reply' }
        $settings = [Xml.XmlReaderSettings]::new()
        $settings.DtdProcessing = [Xml.DtdProcessing]::Ignore
        $settings.XmlResolver = $null
        $xmlReader = [Xml.XmlReader]::Create([IO.MemoryStream]::new($payload), $settings)
        $doc = [Xml.XmlDocument]::new()
        $doc.XmlResolver = $null
        try { $doc.Load($xmlReader) } finally { $xmlReader.Dispose() }
        $list = $doc.SelectSingleNode("/plist/dict/key[.='DeviceList']/following-sibling::*[1][self::array]")
        if ($null -eq $list) { throw 'No device list' }
        $types = $list.SelectNodes("dict/key[.='Properties']/following-sibling::*[1]/key[.='ConnectionType']/following-sibling::*[1]")
        [pscustomobject]@{
            status = 'ListDevices succeeded'
            usb = @($types | Where-Object InnerText -eq 'USB').Count
            network = @($types | Where-Object InnerText -eq 'Network').Count
            total = $list.SelectNodes('dict').Count
        }
    } catch {
        # Never log identifiers from daemon responses or XML exception text.
        [pscustomobject]@{ status = 'ListDevices unavailable or unsupported'; usb = $null; network = $null; total = $null }
    } finally { $client.Dispose() }
}

$functions = @(Get-PnpDevice -PresentOnly | Where-Object {
    $_.InstanceId -match '^USB\\VID_05AC&PID_.*&MI_[0-9A-F]{2}\\'
} | ForEach-Object {
    $device = $_
    $properties = Get-PnpDeviceProperty -InstanceId $device.InstanceId -KeyName @(
        'DEVPKEY_Device_BusReportedDeviceDesc', 'DEVPKEY_Device_ProblemCode', 'DEVPKEY_Device_CompatibleIds'
    )
    $description = ($properties | Where-Object KeyName -eq 'DEVPKEY_Device_BusReportedDeviceDesc').Data
    $compatible = ($properties | Where-Object KeyName -eq 'DEVPKEY_Device_CompatibleIds').Data
    $kind = switch -Regex ($compatible -join ' ') {
        'Class_02&SubClass_0d' { 'NCM control'; break }
        'Class_0a' { 'CDC data'; break }
        'Class_ff&SubClass_2a' { 'Apple AV (Valeria)'; break }
        'Class_ff&SubClass_fe' { 'Apple USBMux'; break }
        default { 'Other Apple function' }
    }
    [pscustomobject]@{
        functionId = $device.InstanceId.Split('\')[1]
        kind = $kind
        descriptor = if ($description -in 'NCM Control','NCM Data','Valeria') { $description } else { $null }
        service = $device.Service
        problemCode = ($properties | Where-Object KeyName -eq 'DEVPKEY_Device_ProblemCode').Data
    }
})
$adapters = @(Get-NetAdapter -IncludeHidden | Where-Object {
    $_.PnPDeviceID -match '^USB\\VID_05AC' -or $_.InterfaceDescription -match 'Apple Mobile Device Ethernet'
} | ForEach-Object {
    $addresses = @(Get-NetIPAddress -InterfaceIndex $_.ifIndex -ErrorAction SilentlyContinue |
        Where-Object AddressState -eq 'Preferred')
    [pscustomobject]@{
        interfaceIndex = $_.ifIndex
        functionId = ([string]$_.PnPDeviceID).Split('\')[1]
        status = [string]$_.Status
        preferredIPv4 = @($addresses | Where-Object AddressFamily -eq IPv4).Count
        preferredIPv6 = @($addresses | Where-Object AddressFamily -eq IPv6).Count
    }
})
[pscustomobject]@{
    mux = Get-MuxCounts
    appleFunctions = $functions
    appleInterfaces = $adapters
    safariReachability = 'Untested. Device services and screen mirroring do not establish an IP path.'
} | ConvertTo-Json -Depth 5
