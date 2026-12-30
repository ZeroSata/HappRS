# Embedded into the isolated test runner. No changes on the Hyper-V host.
$ErrorActionPreference = 'Stop'
$guest = Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters' VirtualMachineName
if ($guest -ne 'HappRS-P3' -or $env:HAPPRS_RECOVERY_CHECK -ne 'P62') { throw 'Wrong guest' }
$nic = @(Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.InterfaceDescription -like 'Microsoft Hyper-V Network Adapter*' })
if ($nic.Count -ne 1 -or $nic[0].Name -ne 'Ethernet') { throw 'Expected one active Hyper-V Ethernet adapter' }
$guid = $nic[0].InterfaceGuid
function Read-GuestBinding {
    $adapter = Get-NetAdapter -Name Ethernet
    if ($adapter.InterfaceGuid -ne $guid) { throw 'Ethernet adapter changed' }
    return Get-NetAdapterBinding -Name Ethernet -ComponentID ms_tcpip6
}
function Wait-GuestRoute {
    for ($i=0; $i -lt 40; $i++) {
        if (Get-NetRoute -InterfaceAlias Ethernet -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue) {
            Start-Sleep -Seconds 3
            return
        }
        Start-Sleep -Milliseconds 500
    }
    throw 'Missing IPv4 gateway'
}
$enabled = (Read-GuestBinding).Enabled
try {
    if ($enabled) { Disable-NetAdapterBinding -Name Ethernet -ComponentID ms_tcpip6 -Confirm:$false }
    Wait-GuestRoute
    if ((Read-GuestBinding).Enabled) { throw 'IPv6 binding still active' }
    Write-Output 'Ethernet IPv6 binding OFF, IPv4 gateway ready'
    $env:HAPPRS_IPV4_ONLY = 'Ethernet'
    & $env:HAPPRS_TEST_IMAGE --ignored --exact xray::live::recovery::ipv4_only --nocapture
    $code = $LASTEXITCODE
} finally {
    if ($enabled) {
        for ($i=0; $i -lt 3; $i++) {
            try {
                if ((Read-GuestBinding).Enabled) { break }
                Enable-NetAdapterBinding -Name Ethernet -ComponentID ms_tcpip6 -Confirm:$false
            } catch { Start-Sleep -Seconds 2 }
        }
    }
    Wait-GuestRoute
    if ((Read-GuestBinding).Enabled -ne $enabled) { throw 'Restore Ethernet IPv6 binding manually' }
    Write-Output "Ethernet IPv6 binding restored, enabled=$enabled"
}
exit $code
