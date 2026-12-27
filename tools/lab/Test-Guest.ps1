[CmdletBinding()]
param([string]$Build = $PSScriptRoot, [switch]$SkipHttps, [switch]$Simulate)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $Build happrs.exe
$expected = (Get-Content -Raw -LiteralPath (Join-Path $Build SHA256.txt)).Trim()
$log = Join-Path $Build ('guest-{0:yyyyMMdd-HHmmssfff}.json' -f (Get-Date))
$result = [ordered]@{ SHA256 = (Get-FileHash -LiteralPath $exe).Hash; Stage = 'hash'; Demo = $true; Simulate = [bool]$Simulate }
$p = $null
try {
    if ($result.SHA256 -ne $expected) { throw 'SHA-256 mismatch' }
    $result.Stage = 'https'
    if (!$SkipHttps) {
        try {
            $result.Https = (Invoke-WebRequest -UseBasicParsing -TimeoutSec 12 -Uri 'https://www.microsoft.com/').StatusCode
        } catch { $result.Https = 'failed' }
    }
    $result.Stage = 'launch'
    $arguments = if ($Simulate) { '--demo --simulate' } else { '--demo' }
    $p = Start-Process -FilePath $exe -ArgumentList $arguments -WindowStyle Normal -PassThru
    $limit = (Get-Date).AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 250
        $p.Refresh()
        if ($p.HasExited) { throw 'Early exit. Check the graphics backend.' }
    } until ($p.MainWindowHandle -ne 0 -or (Get-Date) -ge $limit)
    if (!$p.MainWindowHandle -or !$p.Responding) { throw 'Window not ready' }
    $result.Stage = 'sample'
    $start = $p.TotalProcessorTime
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds 8
    $p.Refresh()
    $result.CpuPercent = [Math]::Round(100 * ($p.TotalProcessorTime - $start).TotalSeconds / $clock.Elapsed.TotalSeconds / [Environment]::ProcessorCount, 2)
    $result.WorkingSetMiB = [Math]::Round($p.WorkingSet64 / 1MB, 1)
    $result.Responding = $p.Responding
    $result.Stage = 'close'
    if (!$p.CloseMainWindow() -or !$p.WaitForExit(10000)) { throw 'Graceful close failed' }
    $result.ExitCode = $p.ExitCode
    if ($p.ExitCode -ne 0 -or !$result.Responding) { throw 'Demo failed' }
    $result.Stage = 'closed'
} finally {
    if ($p -and !$p.HasExited -and $result.Stage -ne 'close') { $null = $p.CloseMainWindow() }
    $result | ConvertTo-Json | Set-Content -LiteralPath $log -Encoding UTF8
    Write-Output $log
}
