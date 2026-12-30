#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^P(34|44|50|60|61|62|63|64|65|71)-[a-f0-9]{7,40}-\d{14}$')][string]$Tag,
    [switch]$NoConnect
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$package = (Resolve-Path "$PSScriptRoot\..\..\target\vm-lab\Builds\$Tag").Path
$report = Join-Path $package 'transfer.txt'
function Write-DeliveryStatus([string]$Message) {
    Add-Content -LiteralPath $report -Encoding UTF8 -Value "$((Get-Date).ToString('s')) $Message"
}
try {
    $launcher = "HappRS-$Tag.exe"
    $links = "HappRS-Links-$Tag.exe"
    $files = @('happrs.exe','p34-tests.exe','xray.exe','LICENSE','LICENSE-circle-flags','LICENSE-lucide',$launcher)
    if (Test-Path -LiteralPath "$package\wintun.dll") { $files += @('wintun.dll','LICENSE-Wintun') }
    if ($Tag -match '^P6[45]-') { $files += @('geoip.dat','geosite.dat') }
    if ($Tag -match '^P(44|50)-') { $files += @('README.txt','SHA256SUMS.txt') }
    if (Test-Path -LiteralPath "$package\$links") { $files += $links }
    $manifest = Get-Content -LiteralPath "$package\manifest.txt"
    foreach ($file in $files) {
        $hash = (Get-FileHash -LiteralPath "$package\$file").Hash
        if ("$hash $file" -notin $manifest) { throw 'Build checksum mismatch' }
    }
    $vm = Get-VM -Name 'HappRS-P3'
    if ($vm.Id -ne '43C5A858-7533-4253-8F75-C931FC4A1ECA') { throw 'Unexpected VM' }
    $snap = Get-VMSnapshot -VM $vm -Name 'Clean-Windows'
    if ($snap.Id -ne '13f09b27-6b0d-4774-b8c6-df13f7a44fd3') { throw 'Unexpected checkpoint' }
    Write-DeliveryStatus "Checkpoint verified. State $($vm.State)"
    if ($vm.State -in @('Off','Saved')) { Start-VM -VM $vm }
    for ($i=0; $i -lt 60; $i++) {
        $vm = Get-VM -Id $vm.Id
        if ($vm.State -eq 'Running' -and "$($vm.Heartbeat)" -like 'Ok*') { break }
        Start-Sleep -Seconds 2
    }
    if ($vm.State -ne 'Running') { throw 'VM is not running' }
    if (!$NoConnect -and !(Get-Process vmconnect -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -like 'HappRS-P3*')) {
        Start-Process -FilePath "$env:SystemRoot\System32\vmconnect.exe" -ArgumentList 'localhost','HappRS-P3' -WindowStyle Normal
    }
    $service = Get-VMIntegrationService -VM $vm | Where-Object Id -like '*6C09BB55-D683-4DA0-8931-C9BF705F6480*'
    if (@($service).Count -ne 1) { throw 'Missing Guest Service Interface' }
    $restore = -not $service.Enabled
    try {
        if ($restore) {
            Enable-VMIntegrationService -VMIntegrationService $service
            Start-Sleep -Seconds 6
        }
        foreach ($file in $files) {
            $to = if ($file -in @($launcher,$links)) { "C:\Users\Public\Desktop\$file" } else { "C:\HappRS-Lab\$Tag\$file" }
            Copy-VMFile -VM $vm -SourcePath "$package\$file" -DestinationPath $to -FileSource Host -CreateFullPath
            Write-DeliveryStatus "Copied $file"
        }
    } finally {
        if ($restore) { Disable-VMIntegrationService -VMIntegrationService $service }
        $after = Get-VMIntegrationService -VM $vm | Where-Object Id -eq $service.Id
        if ($after.Enabled -eq $restore) { throw 'Check Guest Service Interface' }
        Write-DeliveryStatus "Guest Service Interface restored"
    }
    Write-DeliveryStatus 'Delivered. Guest check pending.'
} catch {
    Write-DeliveryStatus $_.Exception.Message
    exit 1
}
