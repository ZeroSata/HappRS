[CmdletBinding()]
param([string]$ReportDirectory = 'D:\HappRS-Lab\Reports')
$ErrorActionPreference = 'Stop'
$vm = Get-VM -Name 'HappRS-P3'
$snapshot = @(Get-VMSnapshot -VM $vm | Where-Object Name -eq 'Clean-Windows')
$status = [ordered]@{
    CheckedAt = [DateTime]::UtcNow.ToString('o')
    Name = $vm.Name
    State = [string]$vm.State
    Heartbeat = [string]$vm.Heartbeat
    HasCleanCheckpoint = ($snapshot.Count -eq 1)
    GuestService = [bool](Get-VMIntegrationService -VM $vm | Where-Object {
        $_.Id -like '*6C09BB55-D683-4DA0-8931-C9BF705F6480*' -and $_.Enabled
    })
}
$file = Join-Path $ReportDirectory ('host-{0:yyyyMMdd-HHmmssfff}.json' -f (Get-Date))
$status | ConvertTo-Json | Set-Content -LiteralPath $file -Encoding UTF8
[pscustomobject]$status
