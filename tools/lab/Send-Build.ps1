[CmdletBinding()]
param(
    [string]$Lab = 'D:\HappRS-Lab',
    [switch]$PackageOnly,
    [switch]$Release,
    [switch]$VmBuild,
    [System.Management.Automation.PSCredential]$GuestCredential
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$reports = New-Item -ItemType Directory -Force -Path (Join-Path $Lab Reports)
$run = '{0:yyyyMMdd-HHmmssfff}-{1}' -f (Get-Date), $PID
$log = Join-Path $reports.FullName "delivery-$run.json"
$result = [ordered]@{ Run = $run; Stage = 'git'; Verified = $false; Completed = $false }
$session = $null
Push-Location $root
try {
    $commit = git rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0 -or $commit -notmatch '^[a-f0-9]{40,64}$') { throw 'Cannot identify HEAD' }
    $result.Commit = $commit
    $dirty = git status --porcelain --untracked-files=normal
    if ($LASTEXITCODE -or $dirty) { throw 'Commit project changes before packaging' }
    $result.Stage = 'build'
    $profile = if ($Release) { 'release' } else { 'debug' }
    $result.Profile = $profile
    $target = Join-Path $root 'target'
    $options = @('build','--locked','--bin','happrs','--target-dir',$target)
    if ($Release) { $options += '--release' }
    $result.VmBuild = [bool]$VmBuild
    $out = $target
    if ($VmBuild) {
        $triple = 'x86_64-pc-windows-msvc'
        $out = Join-Path $target $triple
        $options += @('--features','vm-renderer','--target',$triple)
        $previousFlags = $env:RUSTFLAGS
        try {
            $env:RUSTFLAGS = "$previousFlags -C target-feature=+crt-static"
            cargo @options
        } finally { $env:RUSTFLAGS = $previousFlags }
    } else { cargo @options }
    if ($LASTEXITCODE) { throw 'Cargo build failed' }
    $head = git rev-parse HEAD
    $dirty = git status --porcelain
    if ($LASTEXITCODE -or $head -ne $commit -or $dirty) { throw 'Source changed during build' }

    $result.Stage = 'package'
    $tag = "$($commit.Substring(0,12))-$profile-$run"
    $package = New-Item -ItemType Directory -Path (Join-Path $Lab "Builds\$tag")
    $result.Package = $package.FullName
    $binary = Join-Path $out "$profile\happrs.exe"
    $hash = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash
    $result.SHA256 = $hash
    Copy-Item -LiteralPath $binary, 'assets\LICENSE-circle-flags', 'assets\LICENSE-lucide', "$PSScriptRoot\Test-Guest.ps1" -Destination $package.FullName
    Set-Content -LiteralPath (Join-Path $package.FullName SHA256.txt) -Value $hash -Encoding ASCII
    if ((Get-FileHash (Join-Path $package.FullName happrs.exe)).Hash -ne $hash) { throw 'Packaging mismatch' }
    if ($PackageOnly) {
        $result.Completed = $true
        return
    }

    $result.Stage = 'host'
    $status = & "$PSScriptRoot\Test-Host.ps1" -ReportDirectory $reports.FullName
    if ($status.State -ne 'Running') { throw 'Start HappRS-P3 first' }
    if (!$status.HasCleanCheckpoint) { throw 'Clean-Windows checkpoint missing' }
    $vm = Get-VM -Name 'HappRS-P3'
    $result.Stage = 'guest-session'
    if (!$GuestCredential) { $GuestCredential = Get-Credential -Message 'HappRS-P3 guest account for PowerShell Direct' }
    if (!$GuestCredential) { throw 'Guest sign-in cancelled' }
    $session = New-PSSession -VMId $vm.Id -Credential $GuestCredential
    $dest = "C:\HappRS-Lab\$tag"
    $result.Destination = $dest
    $result.Stage = 'transfer'
    Invoke-Command -Session $session -ArgumentList $dest -ScriptBlock {
        param($path)
        $ErrorActionPreference = 'Stop'
        New-Item -ItemType Directory -Path $path | Out-Null
    }
    foreach ($file in Get-ChildItem -LiteralPath $package.FullName -File) {
        $expected = (Get-FileHash -LiteralPath $file.FullName).Hash
        if ($file.Name -eq 'happrs.exe' -and $expected -ne $hash) { throw 'Build changed' }
        $to = Join-Path $dest $file.Name
        Copy-Item -LiteralPath $file.FullName -Destination $to -ToSession $session
        $actual = Invoke-Command -Session $session -ArgumentList $to -ScriptBlock {
            param($path)
            (Get-FileHash -LiteralPath $path -Algorithm SHA256 -ErrorAction Stop).Hash
        }
        if ($actual -ne $expected) { throw "Guest mismatch for $($file.Name)" }
    }
    $result.Verified = $true
    $result.Completed = $true
    $result.Stage = 'verified'
} finally {
    if ($session) { Remove-PSSession $session -ErrorAction SilentlyContinue }
    Pop-Location
    $result | ConvertTo-Json | Set-Content -LiteralPath $log -Encoding UTF8
    Write-Output $log
}
