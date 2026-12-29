#Requires -RunAsAdministrator
# Hyper-V pause is not a guest ACPI sleep transition.
$ErrorActionPreference = 'Stop'
$id = [guid]'43C5A858-7533-4253-8F75-C931FC4A1ECA'
$vm = Get-VM -Id $id
if ($vm.Name -ne 'HappRS-P3' -or $vm.State -ne 'Running') { throw 'Expected running HappRS-P3' }
$report = Join-Path $PSScriptRoot '..\..\target\vm-lab\p61-resume.log'
try {
    Suspend-VM -VM $vm -Confirm:$false
    if ((Get-VM -Id $id).State -ne 'Paused') { throw 'Pause failed' }
    "Paused $(Get-Date -Format o)" | Set-Content -LiteralPath $report
    Start-Sleep -Seconds 12
} finally {
    $current = Get-VM -Id $id
    if ($current.State -eq 'Paused') { Resume-VM -VM $current -Confirm:$false }
}
$state = (Get-VM -Id $id).State
"$state $(Get-Date -Format o)" | Add-Content -LiteralPath $report
if ($state -ne 'Running') { throw 'Resume failed' }
