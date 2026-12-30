[CmdletBinding()]
param([switch]$Graphical, [switch]$Portable, [switch]$TunCheck, [switch]$LiveTun, [switch]$TunRecovery, [switch]$RoutingCheck, [switch]$GeoCheck, [switch]$LiveGeo, [switch]$MaintenanceCheck)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Push-Location "$PSScriptRoot\..\.."
$previous = $env:RUSTFLAGS
try {
    $head = git rev-parse --short HEAD
    if ($LASTEXITCODE -or $head -notmatch '^[a-f0-9]{7,40}$') { throw 'Missing commit' }
    $dirty = git status --porcelain -- src tests Cargo.toml Cargo.lock build.rs assets
    if ($LASTEXITCODE -or $dirty) { throw 'Uncommitted Rust sources' }
    if ($MaintenanceCheck) {
        if ($RoutingCheck -or $GeoCheck -or $LiveGeo) { throw 'Use -MaintenanceCheck alone' }
        $RoutingCheck = $true
    }
    if ($LiveGeo) {
        if ($RoutingCheck -or $GeoCheck) { throw 'Use -LiveGeo alone' }
        $RoutingCheck = $true
    }
    if ($RoutingCheck) {
        if ($TunRecovery -or $LiveTun -or $TunCheck) { throw 'Use -RoutingCheck alone' }
        $TunCheck = $true
    }
    if ($TunRecovery -and $LiveTun) { throw 'Use -TunRecovery alone' }
    if ($LiveTun -or $TunRecovery) { $TunCheck = $true }
    if ($TunCheck -and ($Portable -or $Graphical)) { throw 'Use -TunCheck alone' }
    $prefix = if ($TunRecovery) { 'P62' } elseif ($LiveTun) { 'P61' } elseif ($TunCheck) { 'P60' } elseif ($Portable) { 'P50' } else { 'P34' }
    if ($RoutingCheck) { $prefix = 'P63' }
    if ($LiveGeo) { $prefix = 'P65' }
    if ($MaintenanceCheck) { $prefix = 'P71' }
    if ($GeoCheck) {
        if ($Graphical -or $Portable -or $TunCheck) { throw 'Use -GeoCheck alone' }
        $prefix = 'P64'
    }
    $tag = "$prefix-$head-$(Get-Date -Format yyyyMMddHHmmss)"
    $dest = (New-Item -ItemType Directory -Path "target\vm-lab\Builds\$tag").FullName
    $archive = "target\vm-lab\Xray-windows-64-v26.12.22.zip"
    if ((Get-FileHash $archive).Hash -ne '911102b2e68f91e38c44a54081657c25c586a1f4119a809b68e24c2e382a369d') { throw 'Unexpected Xray archive' }
    tar -xf $archive -C $dest xray.exe LICENSE wintun.dll LICENSE-Wintun
    if ($LASTEXITCODE) { throw 'Archive extraction failed' }
    if ($GeoCheck -or $LiveGeo) {
        tar -xf $archive -C $dest geoip.dat geosite.dat
        if ($LASTEXITCODE) { throw 'Missing DAT files' }
    }
    if ((Get-FileHash "$dest\wintun.dll").Hash -ne 'e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce') { throw 'Wintun mismatch' }
    $core = (Get-FileHash "$dest\xray.exe").Hash
    if ($core -ne 'ae822a90c80378365c4656b6606b3f226d36aa7cd4c1255c37fb8f031fcab3eb') { throw 'Core mismatch' }
    $triple = 'x86_64-pc-windows-msvc'
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $features = if ($Portable) { 'portable' } else { 'vm-renderer' }
    $options = @('--locked','--bin','happrs','--target',$triple,'--features',$features)
    if ($TunCheck -and !$TunRecovery -and !$RoutingCheck) { $options = @('--locked','--bin','happrs','--target',$triple) }
    $buildProfile = 'debug'
    if ($Portable) {
        $buildProfile = 'release'
        cargo build --release @options
    } else {
        cargo build @options
    }
    if ($LASTEXITCODE) { throw 'Build failed' }
    $messages = cargo test @options --no-run --message-format json
    if ($LASTEXITCODE) { throw 'Test build failed' }
    $test = @($messages | ForEach-Object { ConvertFrom-Json $_ } | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'happrs' -and $_.profile.test -and $_.executable
    })
    if ($test.Count -ne 1) { throw 'Test executable missing' }
    Copy-Item -LiteralPath $test[0].executable -Destination "$dest\p34-tests.exe"
    Copy-Item -LiteralPath "target\$triple\$buildProfile\happrs.exe",'assets\LICENSE-circle-flags','assets\LICENSE-lucide' -Destination $dest
    $version = (Select-String '^version = "([0-9.]+)"' Cargo.toml).Matches[0].Groups[1].Value
    if ($Portable) {
        & "$PSScriptRoot\Export-Portable.ps1" -Source $dest -Name "HappRS-$version-windows-x64-$head" -Tag $tag
    }
    $appHash = (Get-FileHash "$dest\happrs.exe").Hash
    $testHash = (Get-FileHash "$dest\p34-tests.exe").Hash
    $source = Get-Content -Raw -Encoding UTF8 "$PSScriptRoot\P34Guest.cs"
    if ($TunCheck) {
        $source = (Get-Content -Raw -Encoding UTF8 "$PSScriptRoot\P60Guest.cs").Replace('@DLL@',(Get-FileHash "$dest\wintun.dll").Hash)
    }
    if ($GeoCheck -or $LiveGeo) {
        $source = $source.Replace('@IP@',(Get-FileHash "$dest\geoip.dat").Hash).Replace('@SITE@',(Get-FileHash "$dest\geosite.dat").Hash)
    }
    if ($TunRecovery) {
        $source = (Get-Content -Raw -Encoding UTF8 "$PSScriptRoot\P62Guest.cs").Replace('@DLL@',(Get-FileHash "$dest\wintun.dll").Hash)
    }
    $source.Replace('@APP@',$appHash).Replace('@TEST@',$testHash).Replace('@TAG@',$tag).Replace('@CORE@',$core).Replace('@VERSION@',$version) |
        Set-Content -Encoding UTF8 "$dest\guest.cs"
    $launcherOptions = @()
    if ($LiveTun) { $launcherOptions = @('/define:LIVE_TUN') }
    if ($RoutingCheck) { $launcherOptions = @('/define:ROUTING_CHECK') }
    if ($MaintenanceCheck) { $launcherOptions = @('/define:MAINTENANCE') }
    if ($LiveGeo) { $launcherOptions = @('/define:LIVE_GEO') }
    if ($GeoCheck) { $launcherOptions = @('/target:winexe','/define:GUI,GEO') }
    if ($Graphical) { $launcherOptions = @('/target:winexe','/define:GUI') }
    if ($Portable) { $launcherOptions = @('/target:winexe','/define:GUI,PORTABLE') }
    & "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /platform:x64 @launcherOptions "/out:$dest\HappRS-$tag.exe" "$dest\guest.cs"
    if ($LASTEXITCODE) { throw 'Guest launcher build failed' }
    if (!$Portable -and !$TunCheck -and !$GeoCheck) {
        $links = Get-Content -Raw -Encoding UTF8 "$PSScriptRoot\P34Links.cs"
        $links.Replace('@APP@',$appHash).Replace('@TAG@',$tag) | Set-Content -Encoding UTF8 "$dest\links.cs"
        & "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /platform:x64 "/out:$dest\HappRS-Links-$tag.exe" "$dest\links.cs"
        if ($LASTEXITCODE) { throw 'Link registration helper build failed' }
    }
    $files = Get-ChildItem -LiteralPath $dest -File | Where-Object Extension -ne '.cs'
    $files | ForEach-Object { "$( (Get-FileHash -LiteralPath $_.FullName).Hash ) $($_.Name)" } | Set-Content -Encoding ASCII "$dest\manifest.txt"
    Write-Output $dest
} finally {
    $env:RUSTFLAGS = $previous
    Pop-Location
}
